use super::exec::{canonical, source_dependency_paths};
use super::include_scan::{include_trace, lexical_marker_key, scan_includes};
use super::tests::{fake_context, make_closure, make_closure_with_trace};
use super::{TreeWrite, tree, validate};
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn include_trace_requires_complete_parseable_escaped_markers() {
    let tree = tree("escaped marker path");
    let source = tree.write("source with spaces.c", "#include \"header.h\"\n");
    let header = canonical(&tree.write("header.h", "/* empty */\n")).unwrap();
    let source_name = serde_json::to_string(canonical(&source).unwrap().to_str().unwrap()).unwrap();
    let header_name = serde_json::to_string(header.to_str().unwrap()).unwrap();
    let complete = tree.write(
        "complete.i",
        &format!("#line 1 {source_name}\n#line 1 {header_name}\n#line 2 {source_name}\n"),
    );
    let dependencies = BTreeSet::from([header.clone()]);
    let trace = include_trace(&complete, &source, &dependencies).unwrap();
    assert_eq!(trace.bindings.len(), 1);

    let malformed = tree.write("malformed.i", "#line nope \"broken\"\n");
    assert!(include_trace(&malformed, &source, &dependencies).is_err());
    let partial = tree.write(
        "partial.i",
        &format!("#line 1 {source_name}\n#line 1 {header_name}\n"),
    );
    assert!(include_trace(&partial, &source, &dependencies).is_err());
    let unknown = tree.write(
        "unknown.i",
        &format!("#line 1 {source_name}\n#line 1 \"virtual\\\\header.h\"\n"),
    );
    assert!(include_trace(&unknown, &source, &dependencies).is_err());
}

#[cfg(windows)]
#[test]
fn msvc_parent_traversal_through_include_roots_disables_capture() {
    for (name, directive) in [
        ("quoted", "#include \"../value.h\"\n"),
        ("angled", "#include <../value.h>\n"),
    ] {
        let tree = tree(&format!("root parent {name}"));
        let component = tree.write("cl.exe", "compiler");
        let first = tree.0.join("first/include");
        let second = tree.0.join("second/include");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let selected = tree.write("second/value.h", "#define VALUE 2\n");
        let source = tree.write("source/main.c", directive);
        let report = tree.0.join("dependencies.json");
        let include = std::env::join_paths([&first, &second]).unwrap();
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env("INCLUDE", include)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        let selected = canonical(&selected).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| canonical(path).unwrap() == selected)
        );
        let context = fake_context(&component, vec![first, second]);
        assert!(
            make_closure(
                context.compile_identity(),
                paths,
                &context.include_roots,
                Some(&source),
                false,
            )
            .is_err(),
            "{name}"
        );
    }
}

#[cfg(windows)]
#[test]
fn msvc_include_alias_disables_capture() {
    for (name, alias, ordinary_alias) in [
        (
            "macro argument",
            "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
            false,
        ),
        (
            "pasted operator",
            "#define CAT(a, b) a##b\n#define UNUSED \\\n1\nCAT(__pra, gma)(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
            false,
        ),
        (
            "stringized pragma",
            "#define CAT(a, b) a##b\n#define STRINGIZE_INNER(x) #x\n#define STRINGIZE(x) STRINGIZE_INNER(x)\n#define APPLY(x) _Pragma(STRINGIZE(x))\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
            false,
        ),
        (
            "alias already in dependency set",
            "#include \"alias.h\"\n#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n",
            true,
        ),
    ] {
        let tree = tree(&format!("include alias {name}"));
        let component = tree.write("cl.exe", "compiler");
        let source = tree.write("main.c", "#include \"nested/wrapper.h\"\n");
        let wrapper = tree.write(
            "nested/wrapper.h",
            &format!("{alias}#include \"alias.h\"\n"),
        );
        let selected = tree.write("value.h", "#define VALUE 1\n");
        if ordinary_alias {
            tree.write("alias.h", "/* ordinary first include */\n");
        }
        let report = tree.0.join("dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        let selected = canonical(&selected).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| canonical(path).unwrap() == selected),
            "{name}"
        );
        let preprocessed = tree.0.join("preprocessed.i");
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&preprocessed);
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/P")
            .arg(output_argument)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        if !output.status.success() {
            assert_eq!(name, "stringized pragma");
            continue;
        }
        let trace = include_trace(&preprocessed, &source, &paths).unwrap();
        let expected = scan_includes(&wrapper)
            .unwrap()
            .includes
            .into_iter()
            .find(|include| include.marker_line == alias.lines().count() + 1)
            .unwrap();
        assert!(
            trace
                .bindings
                .contains_key(&(expected.marker_origin.clone(), expected.marker_line))
        );
        let context = fake_context(&component, Vec::new());
        assert!(
            make_closure_with_trace(
                context.compile_identity(),
                paths,
                &context.include_roots,
                Some(&source),
                false,
                Some(&trace),
            )
            .is_err(),
            "{name}"
        );
    }
}

#[cfg(windows)]
#[test]
fn msvc_once_suppressed_alias_cannot_hide_a_new_target() {
    let tree = tree("once suppressed alias");
    let component = tree.write("cl.exe", "compiler");
    let source = tree.write(
        "main.c",
        "#include \"value.h\"\n#include \"nested/wrapper.h\"\nint value = VALUE;\n",
    );
    let value = canonical(&tree.write("value.h", "#pragma once\n#define VALUE 1\n")).unwrap();
    let wrapper = canonical(&tree.write(
        "nested/wrapper.h",
        "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n#include \"alias.h\"\n",
    ))
    .unwrap();
    let report = tree.0.join("dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
    assert!(paths.iter().any(|path| canonical(path).unwrap() == value));
    assert!(paths.iter().any(|path| canonical(path).unwrap() == wrapper));

    let preprocessed = tree.0.join("preprocessed.i");
    let mut output_argument = std::ffi::OsString::from("/Fi");
    output_argument.push(&preprocessed);
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/P")
        .arg(output_argument)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let trace = include_trace(&preprocessed, &source, &paths).unwrap();
    let context = fake_context(&component, Vec::new());
    let closure = make_closure_with_trace(
        context.compile_identity(),
        paths,
        &context.include_roots,
        Some(&source),
        false,
        Some(&trace),
    )
    .unwrap();

    let shadow =
        canonical(&tree.write("nested/value.h", "#pragma once\n#define VALUE 2\n")).unwrap();
    let changed_report = tree.0.join("changed-dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&changed_report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let changed =
        source_dependency_paths(&std::fs::read(changed_report).unwrap(), &source).unwrap();
    assert!(
        changed
            .iter()
            .any(|path| canonical(path).unwrap() == shadow)
    );
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[cfg(windows)]
#[test]
fn msvc_once_suppressed_parent_alias_cannot_hide_a_new_target() {
    let tree = tree("once suppressed parent alias");
    let component = tree.write("cl.exe", "compiler");
    let value_path = tree.write("value.h", "#pragma once\n#define VALUE 1\n");
    let value = canonical(&value_path).unwrap();
    let absolute = std::path::absolute(&value_path)
        .unwrap()
        .display()
        .to_string()
        .replace('\\', "/");
    let source = tree.write(
        "work/main.c",
        &format!("#include \"{absolute}\"\n#include \"a/b/wrapper.h\"\nint value = VALUE;\n"),
    );
    tree.write(
        "work/a/b/wrapper.h",
        "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"../value.h\"))\n#include \"alias.h\"\n",
    );
    let report = tree.0.join("dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
    assert!(paths.iter().any(|path| canonical(path).unwrap() == value));

    let preprocessed = tree.0.join("preprocessed.i");
    let mut output_argument = std::ffi::OsString::from("/Fi");
    output_argument.push(&preprocessed);
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/P")
        .arg(output_argument)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let trace = include_trace(&preprocessed, &source, &paths).unwrap();
    let context = fake_context(&component, Vec::new());
    let closure = make_closure_with_trace(
        context.compile_identity(),
        paths,
        &context.include_roots,
        Some(&source),
        false,
        Some(&trace),
    )
    .unwrap();

    let shadow =
        canonical(&tree.write("work/a/value.h", "#pragma once\n#define VALUE 2\n")).unwrap();
    let changed_report = tree.0.join("changed-dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&changed_report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let changed =
        source_dependency_paths(&std::fs::read(changed_report).unwrap(), &source).unwrap();
    assert!(
        changed
            .iter()
            .any(|path| canonical(path).unwrap() == shadow)
    );
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[cfg(windows)]
#[test]
fn msvc_once_suppressed_junction_alias_is_reported_lexically() {
    fn junction(target: &Path, link: &Path) {
        let output = std::process::Command::new("cmd")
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

    let tree = tree("once suppressed junction alias");
    let component = tree.write("cl.exe", "compiler");
    let real = tree.0.join("real");
    std::fs::create_dir(&real).unwrap();
    let original =
        canonical(&tree.write("real/value.h", "#pragma once\n#define VALUE 1\n")).unwrap();
    let shortcut = tree.0.join("shortcut");
    junction(&real, &shortcut);
    let shortcut_value = shortcut.join("value.h");
    let source = tree.write(
        "main.c",
        "#include \"real/value.h\"\n#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias.h\", \"shortcut/value.h\"))\n#include \"alias.h\"\n",
    );
    let report = tree.0.join("dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
    assert!(
        paths
            .iter()
            .any(|path| canonical(path).unwrap() == original)
    );
    let shortcut_marker = lexical_marker_key(&shortcut_value).unwrap();
    assert!(
        paths
            .iter()
            .any(|path| lexical_marker_key(path).unwrap() == shortcut_marker)
    );

    let preprocessed = tree.0.join("preprocessed.i");
    let mut output_argument = std::ffi::OsString::from("/Fi");
    output_argument.push(&preprocessed);
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/P")
        .arg(output_argument)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let trace = include_trace(&preprocessed, &source, &paths).unwrap();
    let context = fake_context(&component, Vec::new());
    assert!(
        make_closure_with_trace(
            context.compile_identity(),
            paths,
            &context.include_roots,
            Some(&source),
            false,
            Some(&trace),
        )
        .is_err()
    );
}

#[cfg(windows)]
#[test]
fn msvc_alias_selection_requires_the_lexical_target() {
    fn junction(target: &Path, link: &Path) {
        let output = std::process::Command::new("cmd")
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

    let tree = tree("lexical alias target");
    let component = tree.write("cl.exe", "compiler");
    let source = tree.write(
        "main.c",
        "#include \"nested/wrapper.h\"\nint value = VALUE;\n",
    );
    let real = tree.0.join("real");
    std::fs::create_dir(&real).unwrap();
    let selected = canonical(&tree.write("real/value.h", "#define VALUE 1\n")).unwrap();
    junction(&real, &tree.0.join("alias"));
    tree.write(
        "nested/wrapper.h",
        "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\nAPPLY(CAT(include_, alias)(\"alias/value.h\", \"real/value.h\"))\n#include \"alias/value.h\"\n",
    );
    let report = tree.0.join("dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
    assert!(
        paths
            .iter()
            .any(|path| canonical(path).unwrap() == selected)
    );

    let preprocessed = tree.0.join("preprocessed.i");
    let mut output_argument = std::ffi::OsString::from("/Fi");
    output_argument.push(&preprocessed);
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/P")
        .arg(output_argument)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let trace = include_trace(&preprocessed, &source, &paths).unwrap();
    let context = fake_context(&component, Vec::new());
    assert!(
        make_closure_with_trace(
            context.compile_identity(),
            paths,
            &context.include_roots,
            Some(&source),
            false,
            Some(&trace),
        )
        .is_err()
    );

    let shadow = canonical(&tree.write("nested/real/value.h", "#define VALUE 2\n")).unwrap();
    let changed_report = tree.0.join("changed-dependencies.json");
    let output = std::process::Command::new("cl")
        .arg("/nologo")
        .arg("/Zs")
        .arg("/sourceDependencies")
        .arg(&changed_report)
        .arg(&source)
        .env_remove("CL")
        .env_remove("_CL_")
        .output()
        .unwrap();
    assert!(output.status.success());
    let changed =
        source_dependency_paths(&std::fs::read(changed_report).unwrap(), &source).unwrap();
    assert!(
        changed
            .iter()
            .any(|path| canonical(path).unwrap() == shadow)
    );
}

#[cfg(windows)]
#[test]
fn msvc_line_remapping_cannot_hide_active_aliases() {
    for (name, remap) in [
        ("filename", "#line 100 \"virtual.h\"\n"),
        ("number only", "#line 100\n"),
    ] {
        let tree = tree(&format!("line remapped alias {name}"));
        let component = tree.write("cl.exe", "compiler");
        let source = tree.write("main.c", "#include \"nested/wrapper.h\"\n");
        tree.write(
            "nested/wrapper.h",
            &format!(
                "#define CAT(a, b) a##b\n#define APPLY(x) __pragma(x)\n{remap}APPLY(CAT(include_, alias)(\"alias.h\", \"value.h\"))\n#include \"alias.h\"\n"
            ),
        );
        let selected = canonical(&tree.write("value.h", "#define VALUE 1\n")).unwrap();
        let report = tree.0.join("dependencies.json");
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/Zs")
            .arg("/sourceDependencies")
            .arg(&report)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success(), "{name}");
        let paths = source_dependency_paths(&std::fs::read(report).unwrap(), &source).unwrap();
        assert!(
            paths
                .iter()
                .any(|path| canonical(path).unwrap() == selected)
        );

        let preprocessed = tree.0.join("preprocessed.i");
        let mut output_argument = std::ffi::OsString::from("/Fi");
        output_argument.push(&preprocessed);
        let output = std::process::Command::new("cl")
            .arg("/nologo")
            .arg("/P")
            .arg(output_argument)
            .arg(&source)
            .env_remove("CL")
            .env_remove("_CL_")
            .output()
            .unwrap();
        assert!(output.status.success(), "{name}");
        let trace = include_trace(&preprocessed, &source, &paths).unwrap();
        let context = fake_context(&component, Vec::new());
        assert!(
            make_closure_with_trace(
                context.compile_identity(),
                paths,
                &context.include_roots,
                Some(&source),
                false,
                Some(&trace),
            )
            .is_err(),
            "{name}"
        );
    }
}
