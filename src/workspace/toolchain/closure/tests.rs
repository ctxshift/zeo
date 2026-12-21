use super::exec::{
    canonical, identity, link, snapshot_files, source_dependency_paths, validate_files,
};
use super::include_scan::{
    DepfilePreprocessor, IncludeBinding, IncludeTrace, include_absence_witnesses,
    lexical_marker_key, literal_includes,
};
use super::{
    AppleTopologyMode, CLOSURE_SCHEMA, CONTEXT_SCHEMA, CompileProof, DependencyClosure,
    PathIdentity, PreprocessorWitness, SearchResolution, Toolchain, ToolchainContext,
    ToolchainDriver, TreeWrite, recipe, resolve, tree, validate,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(super) fn fake_context(component: &Path, include_roots: Vec<PathBuf>) -> ToolchainContext {
    ToolchainContext {
        command_line_defines: false,
        schema: CONTEXT_SCHEMA.into(),
        driver: ToolchainDriver::Msvc,
        supports_link_cache: true,
        compile_recipe: "compile".into(),
        link_recipe: "link".into(),
        archive_recipe: "archive".into(),
        components: snapshot_files([component.to_owned()]).unwrap(),
        absent_components: Vec::new(),
        ignored_include_roots: Vec::new(),
        include_roots: include_roots
            .into_iter()
            .map(|root| identity(&root).unwrap())
            .collect(),
        apple_sdk_settings: None,
        apple_topology: AppleTopologyMode::Disabled,
        implicit_darwin_frameworks: false,
        library_roots: Vec::new(),
        environment: BTreeMap::new(),
    }
}

#[test]
fn implicit_darwin_frameworks_require_replay_without_apple_topology() {
    let root = tree("implicit-darwin-frameworks");
    let source = root.0.join("unit.c");
    let depfile = root.0.join("unit.d");
    std::fs::write(&source, "int unit(void) { return 1; }\n").unwrap();
    std::fs::write(&depfile, "unit.o: unit.c\n").unwrap();
    let mut context = fake_context(&source, Vec::new());
    let flat = super::compile_depfile(&context, &source, &depfile, None).unwrap();
    assert!(flat.closures[0].is_some());
    assert!(flat.fallback_inputs.is_empty());

    context.implicit_darwin_frameworks = true;
    let darwin = super::compile_depfile(&context, &source, &depfile, None).unwrap();
    assert!(darwin.closures[0].is_none());
    assert_eq!(darwin.fallback_inputs.len(), 1);
}

#[test]
fn apple_numeric_macro_proof_understands_grouping_but_rejects_tainted_expansion() {
    use super::include_scan::{
        FileStaticAnalysis, MacroOperands, analyze_dependency_bytes,
        apple_closure_has_tainted_uses, prove_macro_operands,
    };

    let resource_header = analyze_dependency_bytes(
        b"#define JOIN(a, b) a ## b\n\
          #define JOIN3(a, b, c) a ## b ## c\n\
          #define INT_C(v, s) JOIN(v, s)\n\
          #define UINT_C(v, s) JOIN(v ## U, s)\n\
          #define SIGNED_SUFFIX __INT16_C_SUFFIX__\n\
          #define UNSIGNED_SUFFIX LL\n\
          #define SUFFIX_ALIAS UNSIGNED_SUFFIX\n\
          #define INT16_C(v) INT_C(v, SIGNED_SUFFIX)\n\
          #define UINT64_C(v) UINT_C(v, SUFFIX_ALIAS)\n\
          #define INT16_MAX INT16_C(32767)\n\
          #define INTN_MAX(n) JOIN3(INT, n, _MAX)\n\
          #define UNUSED(x) 0\n\
          #if UNUSED(__has_feature)\n\
          #endif\n\
          #if INTN_MAX(__WCHAR_WIDTH__) > 0\n\
          #endif\n\
          unsigned long long limit = UINT64_C(1);\n",
        true,
    );
    assert!(matches!(resource_header, FileStaticAnalysis::Static(_)));
    let probe = |names: &[&str]| {
        // Clang diagnoses this intrinsic if the probe emits it without arguments.
        if names.contains(&"__has_feature") {
            BTreeSet::new()
        } else {
            names.iter().map(|name| (*name).to_owned()).collect()
        }
    };
    let predefined =
        MacroOperands::from_dump(b"#define __INT16_C_SUFFIX__ L\n#define __WCHAR_WIDTH__ 16\n")
            .unwrap()
            .with_probe(&probe);

    let tainted = |body| {
        let sdk_header = analyze_dependency_bytes(body, true);
        assert!(matches!(sdk_header, FileStaticAnalysis::Static(_)));
        let analyses = [&resource_header, &sdk_header];
        let operands = prove_macro_operands(&analyses, Some(&predefined));
        apple_closure_has_tainted_uses(&analyses, &operands)
    };
    assert!(!tainted(
        b"#undef INT16_C\n#define INT16_C(v) ((v))\n\
          #undef UINT64_C\n#define UINT64_C(v) (v ## ULL)\n"
    ));
    assert!(!tainted(
        b"#undef UINT64_C\n#define UINT64_C(v) ((v) == 42 ? 43ULL : v ## ULL)\n"
    ));
    assert!(tainted(
        b"#define BAD_SUFFIX JOIN(_Prag, ma)(\"pack(pop)\")\n\
          #undef INT16_C\n#define INT16_C(v) (JOIN(v, BAD_SUFFIX))\n"
    ));
    assert!(tainted(
        b"#define BAD_VALUE JOIN(_Prag, ma)(\"pack(pop)\")\n\
          #undef INT16_C\n#define INT16_C(v) ((v) + BAD_VALUE)\n"
    ));
}

#[test]
fn unproven_secondary_forwarding_arguments_require_replay() {
    use super::include_scan::{
        FileStaticAnalysis, MacroOperands, analyze_dependency_bytes,
        apple_closure_has_tainted_uses, closure_has_tainted_uses, prove_macro_operands,
    };

    let probe = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let predefined = MacroOperands::from_dump(b"#define __STDC__ 1\n")
        .unwrap()
        .with_probe(&probe);
    for (helpers, name, replacement, condition) in [
        (
            "",
            "NUM(v)",
            r#"JOIN(v, U + __has_ ## include("optional.h"))"#,
            "NUM(0)",
        ),
        (
            "#define FORWARD(a,b) JOIN(a,b)\n",
            "FLAG(x)",
            "FORWARD(x, __has_ ## include(<Cargo.toml>))",
            "FLAG(1) == 11",
        ),
        (
            "#define JOIN3(a,b,c) a ## b ## c\n",
            "CHECK(v)",
            r#"JOIN3(v, U + __has_, include("optional.h"))"#,
            "CHECK(0)",
        ),
        (
            concat!(
                "#define JOIN3(a,b,c) a ## b ## c\n",
                "#define FORWARD(a,b,c) JOIN3(a,b,c)\n",
                "#define PART U + __has_\n",
                "#define LEFT PART\n",
                "#define RIGHT include(\"optional.h\")\n",
            ),
            "CHECK(v)",
            "FORWARD(v, LEFT, RIGHT)",
            "CHECK(0)",
        ),
    ] {
        for (open, close) in [("", ""), ("(", ")")] {
            let source = format!(
                "#define JOIN(a,b) a ## b\n{helpers}\
                 #define {name} {open}{replacement}{close}\n\
                 #if {condition}\n#endif\n"
            );
            for apple in [false, true] {
                let analysis = analyze_dependency_bytes(source.as_bytes(), apple);
                assert!(matches!(analysis, FileStaticAnalysis::Static(_)));
                let analyses = [&analysis];
                let needs_replay = if apple {
                    let operands = prove_macro_operands(&analyses, Some(&predefined));
                    apple_closure_has_tainted_uses(&analyses, &operands)
                } else {
                    closure_has_tainted_uses(&analyses, false, Some(&predefined))
                        && closure_has_tainted_uses(&analyses, true, Some(&predefined))
                };
                assert!(needs_replay, "apple={apple}: {source}");
            }
        }
    }
}

#[test]
fn unproven_paste_boundaries_require_replay() {
    use super::include_scan::{
        FileStaticAnalysis, MacroOperands, analyze_dependency_bytes,
        apple_closure_has_tainted_uses, closure_has_tainted_uses, prove_macro_operands,
    };

    let probe = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let predefined = MacroOperands::from_dump(b"#define __STDC__ 1\n")
        .unwrap()
        .with_probe(&probe);
    for source in [
        concat!(
            "#define JOIN3(a,b,c) a ## b ## c\n",
            "#define CHECK() JOIN3(0, U + __has_, include(\"optional.h\"))\n",
            "#if CHECK()\n#endif\n",
        ),
        concat!(
            "#define JOIN4(a,b,c,d) a ## b ## c ## d\n",
            "#define CHECK(x,y,z) JOIN4(x,U,y,z)\n",
            "#if CHECK(0,L + __has_,include(\"second.h\"))\n#endif\n",
        ),
        concat!(
            "#define JOIN3(a,b,c) a ## U ## b ## c\n",
            "#define FORWARD(a,b,c) JOIN3(a,b,c)\n",
            "#define PART L + __has_\n",
            "#define LEFT PART\n",
            "#define RIGHT include(\"optional.h\")\n",
            "#define CHECK(v) FORWARD(v,LEFT,RIGHT)\n",
            "#if CHECK(0)\n#endif\n",
        ),
    ] {
        for apple in [false, true] {
            let analysis = analyze_dependency_bytes(source.as_bytes(), apple);
            assert!(matches!(analysis, FileStaticAnalysis::Static(_)));
            let analyses = [&analysis];
            if apple {
                let operands = prove_macro_operands(&analyses, Some(&predefined));
                assert!(
                    apple_closure_has_tainted_uses(&analyses, &operands),
                    "{source}"
                );
            } else {
                for msvc in [false, true] {
                    assert!(
                        closure_has_tainted_uses(&analyses, msvc, Some(&predefined)),
                        "msvc={msvc}: {source}",
                    );
                }
            }
        }
    }
}

#[test]
fn bare_carriage_returns_require_preprocessor_replay() {
    use super::include_scan::{FileStaticAnalysis, analyze_dependency_file};

    let root = tree("bare-cr-splice");
    let file = root.0.join("unit.c");
    for apple in [false, true] {
        std::fs::write(&file, b"#if __has_inclu\\\rde(\"marker.h\")\r#endif\r").unwrap();
        assert!(matches!(
            analyze_dependency_file(&file, apple).unwrap(),
            FileStaticAnalysis::Dynamic
        ));
        std::fs::write(&file, b"#inclu\\\r\nde \"marker.h\"\r\n").unwrap();
        assert!(matches!(
            analyze_dependency_file(&file, apple).unwrap(),
            FileStaticAnalysis::Static(_)
        ));
    }
}

pub(super) fn make_closure(
    recipe: &str,
    paths: BTreeSet<PathBuf>,
    roots: &[PathIdentity],
    source: Option<&Path>,
    libraries_only: bool,
) -> Result<DependencyClosure, String> {
    make_closure_with_trace(recipe, paths, roots, source, libraries_only, None)
}

pub(super) fn make_closure_with_trace(
    recipe: &str,
    paths: BTreeSet<PathBuf>,
    roots: &[PathIdentity],
    source: Option<&Path>,
    libraries_only: bool,
    trace: Option<&IncludeTrace>,
) -> Result<DependencyClosure, String> {
    let files = snapshot_files(paths)?;
    let mut searches = Vec::new();
    for selected in &files {
        if libraries_only
            && !selected
                .path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lib"))
        {
            continue;
        }
        let candidates = roots
            .iter()
            .filter_map(|root| {
                selected
                    .path
                    .strip_prefix(&root.path)
                    .or_else(|_| selected.target.strip_prefix(&root.target))
                    .ok()
                    .map(Path::to_owned)
            })
            .collect::<Vec<_>>();
        // A dependency reached through an absolute include/input legitimately
        // need not match search-root precedence. Record a shadowing witness only
        // where the captured result can be re-derived from the ordered roots.
        if let Some((relative, resolved)) = candidates.into_iter().find_map(|relative| {
            resolve(roots, &relative)
                .ok()
                .flatten()
                .and_then(|resolved| {
                    (resolved.target == selected.target).then_some((relative, resolved))
                })
        }) {
            searches.push(SearchResolution {
                roots: roots.to_vec(),
                relative,
                selected: resolved,
            });
        }
    }
    let absent = if libraries_only {
        Vec::new()
    } else {
        include_absence_witnesses(
            &files,
            roots,
            source.ok_or("compile closure requires source")?,
            trace,
        )?
    };
    Ok(DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: recipe.into(),
        files,
        searches,
        absent,
        present: Vec::new(),
        compile_proof: if libraries_only {
            None
        } else {
            Some(CompileProof::Preprocessor(PreprocessorWitness {
                source: snapshot_files([source
                    .ok_or("compile closure requires source")?
                    .to_owned()])?
                .pop()
                .unwrap(),
                digest: String::new(),
            }))
        },
    })
}

fn parse_source_dependencies(
    context: &ToolchainContext,
    bytes: &[u8],
    expected_source: &Path,
) -> Result<DependencyClosure, String> {
    let files = source_dependency_paths(bytes, expected_source)?;
    make_closure_with_trace(
        &context.compile_recipe,
        files,
        &context.include_roots,
        Some(expected_source),
        false,
        None,
    )
}

#[test]
fn closure_tracks_used_content_but_not_unused_files() {
    let tree = tree("used");
    let component = tree.write("cl.exe", "compiler");
    let root = canonical(&tree.0.join("include")).unwrap_or_else(|_| {
        std::fs::create_dir(tree.0.join("include")).unwrap();
        canonical(&tree.0.join("include")).unwrap()
    });
    let used = canonical(&tree.write("include/used.h", "used-one")).unwrap();
    let unused = tree.write("include/unused.h", "unused-one");
    let context = fake_context(&component, vec![root.clone()]);
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([used]),
        &context.include_roots,
        Some(&component),
        false,
    )
    .unwrap();
    let identity = validate(&context, &closure).unwrap().unwrap();
    std::fs::write(unused, "unused-two").unwrap();
    assert_eq!(validate(&context, &closure).unwrap().unwrap(), identity);
    tree.write("include/new-unused-sdk-file.h", "unrelated");
    assert_eq!(validate(&context, &closure).unwrap().unwrap(), identity);
}

#[test]
fn angle_include_does_not_probe_the_includer_directory() {
    let tree = tree("angle include");
    let component = tree.write("cl.exe", "compiler");
    std::fs::create_dir(tree.0.join("include")).unwrap();
    let root = canonical(&tree.0.join("include")).unwrap();
    let header = canonical(&tree.write("include/value.h", "#define VALUE 1\n")).unwrap();
    let source = tree.write("main.c", "#include <value.h>\n");
    let context = fake_context(&component, vec![root]);
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([header]),
        &context.include_roots,
        Some(&source),
        false,
    )
    .unwrap();
    let before = validate(&context, &closure).unwrap().unwrap();
    tree.write("value.h", "unused for an angle include");
    assert_eq!(validate(&context, &closure).unwrap().unwrap(), before);
}

#[test]
fn inactive_unresolved_literal_does_not_disable_capture() {
    let tree = tree("inactive literal");
    let component = tree.write("cl.exe", "compiler");
    std::fs::create_dir(tree.0.join("include")).unwrap();
    let root = canonical(&tree.0.join("include")).unwrap();
    let header = canonical(&tree.write("include/value.h", "#define VALUE 1\n")).unwrap();
    let source = tree.write(
        "main.c",
        "#if 0\n#include \"missing.h\"\n#endif\n#include <value.h>\n",
    );
    let context = fake_context(&component, vec![root]);
    let includes = literal_includes(&source).unwrap();
    let active = includes
        .iter()
        .find(|include| include.path == Path::new("value.h"))
        .unwrap();
    let trace = IncludeTrace {
        bindings: BTreeMap::from([(
            (active.marker_origin.clone(), active.marker_line),
            IncludeBinding {
                selected: header.clone(),
                selected_marker: lexical_marker_key(&header).unwrap(),
                quoted_directories: Vec::new(),
            },
        )]),
        includes,
    };
    assert!(
        make_closure_with_trace(
            context.compile_identity(),
            BTreeSet::from([header]),
            &context.include_roots,
            Some(&source),
            false,
            Some(&trace),
        )
        .is_ok()
    );
}

#[test]
fn unsupported_include_probes_disable_closure_capture() {
    let tree = tree("unsupported include probe");
    let macro_include = tree.write("macro.c", "#include HEADER\n");
    let conditional = tree.write(
        "conditional.c",
        "#if __has_include(\"optional.h\")\n#endif\n",
    );
    assert!(literal_includes(&macro_include).is_err());
    assert!(literal_includes(&conditional).is_err());
}

#[test]
fn closure_detects_same_size_content_and_new_earlier_candidates() {
    let tree = tree("resolution");
    let component = tree.write("cl.exe", "compiler");
    std::fs::create_dir(tree.0.join("first")).unwrap();
    std::fs::create_dir(tree.0.join("second")).unwrap();
    let first = canonical(&tree.0.join("first")).unwrap();
    let second = canonical(&tree.0.join("second")).unwrap();
    let used_path = tree.write("second/value.h", "alpha");
    let used = canonical(&used_path).unwrap();
    let context = fake_context(&component, vec![first.clone(), second.clone()]);
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([used]),
        &context.include_roots,
        Some(&component),
        false,
    )
    .unwrap();
    let modified = used_path.metadata().unwrap().modified().unwrap();
    std::fs::write(&used_path, "bravo").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&used_path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert!(validate(&context, &closure).unwrap().is_none());

    let used = canonical(&tree.write("second/value.h", "alpha")).unwrap();
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([used]),
        &context.include_roots,
        Some(&component),
        false,
    )
    .unwrap();
    tree.write("first/value.h", "shadow");
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[test]
fn old_or_corrupt_closure_metadata_never_validates() {
    let tree = tree("metadata");
    let component = tree.write("cl.exe", "compiler");
    let context = fake_context(&component, Vec::new());
    let mut closure = DependencyClosure {
        schema: "old-schema".into(),
        recipe: context.compile_identity().into(),
        files: Vec::new(),
        searches: Vec::new(),
        absent: Vec::new(),
        present: Vec::new(),
        compile_proof: None,
    };
    assert!(validate(&context, &closure).unwrap().is_none());
    closure.schema = CLOSURE_SCHEMA.into();
    assert!(validate(&context, &closure).unwrap().is_none());
    closure.recipe = "wrong-recipe".into();
    assert!(validate(&context, &closure).unwrap().is_none());
    assert!(serde_json::from_slice::<DependencyClosure>(b"{corrupt").is_err());
}

#[test]
fn old_closures_are_rejected_even_with_a_valid_proof() {
    let tree = tree("old-compile-proof");
    let source = tree.write("unit.c", "int value(void) { return 1; }\n");
    let depfile = tree.write("unit.d", "unit.o: unit.c\n");
    let context = fake_context(&source, Vec::new());
    let mut closure = super::compile_depfile(&context, &source, &depfile, None)
        .unwrap()
        .closures
        .pop()
        .flatten()
        .unwrap();
    assert!(validate(&context, &closure).unwrap().is_some());
    for schema in [
        "zeo-dependency-closure-v8",
        "zeo-dependency-closure-v9",
        "zeo-dependency-closure-v10",
        "zeo-dependency-closure-v11",
        "zeo-dependency-closure-v12",
    ] {
        closure.schema = schema.into();
        assert!(validate(&context, &closure).unwrap().is_none());
    }
}

#[test]
fn link_closure_tracks_selected_library_only() {
    let tree = tree("library");
    let component = tree.write("link.exe", "linker");
    std::fs::create_dir(tree.0.join("lib")).unwrap();
    let root = canonical(&tree.0.join("lib")).unwrap();
    let used_path = tree.write("lib/used.lib", "used-library");
    let used = canonical(&used_path).unwrap();
    let unused = tree.write("lib/unused.lib", "unused-library");
    let mut context = fake_context(&component, Vec::new());
    context.library_roots = vec![identity(&root).unwrap()];
    let closure = make_closure(
        context.link_identity(false),
        BTreeSet::from([used]),
        &context.library_roots,
        None,
        true,
    )
    .unwrap();
    let identity = validate(&context, &closure).unwrap().unwrap();
    std::fs::write(unused, "other-library!").unwrap();
    assert_eq!(validate(&context, &closure).unwrap().unwrap(), identity);
    std::fs::write(used_path, "newd-library").unwrap();
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[test]
fn second_validation_detects_mid_build_tool_mutation() {
    let tree = tree("component");
    let component = tree.write("cl.exe", "old-tool");
    let context = fake_context(&component, Vec::new());
    std::fs::write(component, "new-tool").unwrap();
    assert!(!validate_context_for_test(&context));
}

#[test]
fn runtime_component_mutation_invalidates_context() {
    let tree = tree("runtime component");
    let runtime = tree.write("ucrtbase.dll", "old-runtime");
    let context = fake_context(&runtime, Vec::new());
    std::fs::write(runtime, "new-runtime").unwrap();
    assert!(!validate_context_for_test(&context));
}

#[test]
fn quoted_include_in_includer_directory_invalidates_resolution() {
    let tree = tree("nested quoted shadow");
    let component = tree.write("cl.exe", "compiler");
    std::fs::create_dir_all(tree.0.join("first/nested")).unwrap();
    std::fs::create_dir(tree.0.join("second")).unwrap();
    let first = canonical(&tree.0.join("first")).unwrap();
    let second = canonical(&tree.0.join("second")).unwrap();
    let wrapper =
        canonical(&tree.write("first/nested/wrapper.h", "#include \"value.h\"\n")).unwrap();
    let value = canonical(&tree.write("second/value.h", "#define VALUE 1\n")).unwrap();
    let context = fake_context(&component, vec![first.clone(), second.clone()]);
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([wrapper, value]),
        &context.include_roots,
        Some(&tree.write("main.c", "#include <nested/wrapper.h>\n")),
        false,
    )
    .unwrap();
    assert!(validate(&context, &closure).unwrap().is_some());

    tree.write("first/nested/value.h", "#define VALUE 2\n");
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[test]
fn dependency_snapshot_must_predate_artifact_production() {
    let tree = tree("precompile baseline");
    let component = tree.write("cl.exe", "compiler");
    std::fs::create_dir(tree.0.join("include")).unwrap();
    let root = canonical(&tree.0.join("include")).unwrap();
    let header = tree.write("include/value.h", "before");
    let context = fake_context(&component, vec![root]);
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([canonical(&header).unwrap()]),
        &context.include_roots,
        Some(&component),
        false,
    )
    .unwrap();
    std::fs::write(&header, "after!").unwrap();
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[test]
fn linker_capture_rejects_partial_nonempty_reports() {
    let tree = tree("partial link report");
    let component = tree.write("link.exe", "linker");
    std::fs::create_dir(tree.0.join("lib")).unwrap();
    let explicit = tree.write("main.obj", "object");
    let implicit = tree.write("lib/one-default.lib", "library");
    let report = tree.write("inputs.rsp", &format!("\"{}\"\n", implicit.display()));
    let mut context = fake_context(&component, Vec::new());
    context.library_roots = vec![identity(&tree.0.join("lib")).unwrap()];

    assert!(link(&context, &report, &[explicit], b"").is_err());
}

#[test]
fn complete_link_reports_track_implicit_libraries_and_shadowing() {
    let tree = tree("complete link report");
    let component = tree.write("link.exe", "linker");
    let first = tree.0.join("first");
    let second = tree.0.join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let explicit = tree.write("main.obj", "object");
    let implicit = tree.write("second/default.lib", "library");
    let report = tree.write("inputs.rsp", &format!("\"{}\"\n", explicit.display()));
    let verbose = format!(
        "Searching libraries\n    Searching {}:\nFinished searching libraries\n",
        implicit.display()
    );
    let mut context = fake_context(&component, Vec::new());
    context.library_roots = vec![identity(&first).unwrap(), identity(&second).unwrap()];
    let closure = link(&context, &report, &[explicit], verbose.as_bytes()).unwrap();
    assert!(
        !closure.searches.is_empty(),
        "{:?} {:?}",
        closure.files,
        context.library_roots
    );
    assert!(validate(&context, &closure).unwrap().is_some());
    std::fs::write(&implicit, "changed").unwrap();
    assert!(validate(&context, &closure).unwrap().is_none());
    std::fs::write(&implicit, "library").unwrap();
    tree.write("first/default.lib", "shadow");
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn apple_link_capture_checks_actual_missing_and_late_changed_inputs() {
    use super::super::apple::AppleProbe;
    use std::time::{Duration, SystemTime};

    let scratch = tree("apple-link-closure");
    let root = scratch.0.canonicalize().unwrap();
    let sdk = root.join("SDK");
    let system = sdk.join("usr/lib/libSystem.tbd");
    std::fs::create_dir_all(system.parent().unwrap()).unwrap();
    std::fs::write(&system, "one").unwrap();
    let runtime = root.join("libclang_rt.osx.a");
    let object = root.join("unit.o");
    std::fs::write(&runtime, "runtime").unwrap();
    std::fs::write(&object, "object").unwrap();
    let missing = sdk.join("usr/lib/libSystem.dylib");
    let output = root.join("image");
    let report = root.join("dependencies.dat");
    let mut bytes = b"\x00@(#)PROGRAM:ld PROJECT:ld-1167.5\n\0".to_vec();
    for (opcode, path) in [
        (0x10, &system),
        (0x10, &runtime),
        (0x10, &object),
        (0x11, &missing),
        (0x40, &output),
    ] {
        bytes.push(opcode);
        bytes.extend(path.as_os_str().as_encoded_bytes());
        bytes.push(0);
    }
    std::fs::write(&report, bytes).unwrap();
    let context = fake_context(&runtime, Vec::new());
    let apple = AppleProbe::with_test_link_paths(sdk, runtime);
    let capture = |started| {
        super::apple_link(
            &context,
            &apple,
            &report,
            &output,
            std::slice::from_ref(&object),
            started,
        )
    };
    let closure = capture(SystemTime::now() + Duration::from_secs(1))
        .unwrap()
        .unwrap();
    assert_eq!(closure.files.len(), 2);
    crate::metrics::enable();
    assert!(super::validate_apple_link(&context, &closure, &apple));
    assert_eq!(crate::metrics::observed_count("fingerprint_files"), 0);
    let modified = std::fs::metadata(&system).unwrap().modified().unwrap();
    let started = SystemTime::now() - Duration::from_millis(1);
    let mut file = std::fs::File::create(&system).unwrap();
    std::io::Write::write_all(&mut file, b"two").unwrap();
    file.set_modified(modified).unwrap();
    assert!(!super::validate_apple_link(&context, &closure, &apple));
    assert!(crate::metrics::observed_count("fingerprint_files") > 0);
    assert!(capture(started).is_err());
    std::fs::write(&system, "one").unwrap();
    assert!(super::validate_apple_link(&context, &closure, &apple));
    std::fs::write(&missing, "shadow").unwrap();
    assert!(!super::validate_apple_link(&context, &closure, &apple));
    crate::metrics::finish(crate::metrics::Outcome::Success);
}

#[test]
fn source_dependency_includes_field_is_mandatory() {
    let tree = tree("partial source report");
    let component = tree.write("cl.exe", "compiler");
    let source = tree.write("main.c", "int main(void) { return 0; }\n");
    let context = fake_context(&component, Vec::new());
    let bytes = serde_json::to_vec(&serde_json::json!({
        "Version": "1.2",
        "Data": { "Source": source }
    }))
    .unwrap();
    assert!(parse_source_dependencies(&context, &bytes, &source).is_err());
    let bytes = serde_json::to_vec(&serde_json::json!({
        "Version": "1.2",
        "Data": { "Source": source, "Includes": [] }
    }))
    .unwrap();
    assert!(parse_source_dependencies(&context, &bytes, &source).is_err());
}

#[cfg(windows)]
#[test]
fn supported_context_includes_system_and_allocator_runtime_components() {
    let toolchain = Toolchain::new(
        &crate::config::Profile::named("iteration").unwrap(),
        false,
        false,
        crate::config::ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let names = context
        .components
        .iter()
        .filter_map(|component| component.path.file_name())
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .collect::<BTreeSet<_>>();
    assert!(names.contains("ucrtbase.dll"));
    assert!(names.contains("tbbmalloc.dll"));
}

#[cfg(windows)]
fn write_msvc_tool_bin(bin: &Path, machine: u16) {
    use super::{COMPONENT_SPECS, ComponentRoot, MSVC_UNWIND_RUNTIME};

    // DOS header, PE signature, COFF header, and the PE32+ fixed header.
    let mut image = [0; 0x40 + 4 + 20 + 112];
    image[..2].copy_from_slice(b"MZ");
    image[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(b"PE\0\0");
    image[0x44..0x46].copy_from_slice(&machine.to_le_bytes());
    image[0x54..0x56].copy_from_slice(&112u16.to_le_bytes());
    image[0x56..0x58].copy_from_slice(&2u16.to_le_bytes());
    image[0x58..0x5a].copy_from_slice(&0x20bu16.to_le_bytes());

    std::fs::create_dir_all(bin).unwrap();
    for spec in COMPONENT_SPECS {
        if matches!(spec.root, ComponentRoot::ToolBin) && spec.name != MSVC_UNWIND_RUNTIME {
            let path = bin.join(spec.name);
            let bytes = if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
            {
                image.as_slice()
            } else {
                spec.name.as_bytes()
            };
            std::fs::write(path, bytes).unwrap();
        }
    }
}

#[cfg(windows)]
#[test]
fn native_arm64_context_tracks_the_adjacent_unwind_runtime() {
    use super::{MSVC_UNWIND_RUNTIME, msvc_context, validate_context};

    let tree = tree("native arm64 compiler components");
    let bin = tree.0.join("bin/HostArm64/arm64");
    write_msvc_tool_bin(&bin, 0xaa64);
    let unwind_path = bin.join(MSVC_UNWIND_RUNTIME);
    let toolchain = Toolchain::new(
        &crate::config::Profile::named("iteration").unwrap(),
        false,
        false,
        crate::config::ArtifactKind::Executable,
    )
    .unwrap();
    let missing_runtime = format!(
        "supported MSVC layout is incomplete: {} is missing",
        unwind_path.display()
    );
    assert_eq!(
        msvc_context(&toolchain, &bin, "x86_64").unwrap_err(),
        missing_runtime
    );

    let absent = msvc_context(&toolchain, &bin, "aarch64").unwrap();
    assert!(validate_context(&toolchain, &absent));
    std::fs::write(&unwind_path, "unwind runtime").unwrap();
    assert!(!validate_context(&toolchain, &absent));

    let present = msvc_context(&toolchain, &bin, "aarch64").unwrap();
    assert!(validate_context(&toolchain, &present));
    assert_ne!(absent.compile_identity(), present.compile_identity());
    assert_ne!(absent.link_identity(false), present.link_identity(false));
    assert_ne!(absent.link_identity(true), present.link_identity(true));
    std::fs::write(&unwind_path, "altered runtime").unwrap();
    assert!(!validate_context(&toolchain, &present));

    std::fs::remove_file(&unwind_path).unwrap();
    let other_bin = tree.0.join("bin/Hostx64/arm64");
    std::fs::rename(bin.parent().unwrap(), other_bin.parent().unwrap()).unwrap();
    assert_eq!(
        msvc_context(&toolchain, &other_bin, "aarch64").unwrap_err(),
        format!(
            "supported MSVC layout is incomplete: {} is missing",
            other_bin.join(MSVC_UNWIND_RUNTIME).display()
        )
    );
}

#[cfg(windows)]
#[test]
fn native_arm64_context_rejects_x64_host_tools_through_junction() {
    use super::{MSVC_UNWIND_RUNTIME, msvc_context};

    let tree = tree("native arm64 compiler junction");
    let bin = tree.0.join("bin/HostArm64/arm64");
    let physical_bin = tree.0.join("bin/Hostx64/x64");
    write_msvc_tool_bin(&physical_bin, 0x8664);
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    junction(&physical_bin, &bin);
    let toolchain = Toolchain::new(
        &crate::config::Profile::named("iteration").unwrap(),
        false,
        false,
        crate::config::ArtifactKind::Executable,
    )
    .unwrap();
    let x64_context = msvc_context(&toolchain, &bin, "aarch64");
    let native_bin = tree.0.join("native");
    write_msvc_tool_bin(&native_bin, 0xaa64);
    std::fs::copy(native_bin.join("cl.exe"), physical_bin.join("cl.exe")).unwrap();
    let mixed_context = msvc_context(&toolchain, &bin, "aarch64");
    std::fs::remove_dir(&bin).unwrap();
    let missing_runtime = format!(
        "supported MSVC layout is incomplete: {} is missing",
        bin.join(MSVC_UNWIND_RUNTIME).display()
    );
    assert_eq!(x64_context.unwrap_err(), missing_runtime);
    assert_eq!(mixed_context.unwrap_err(), missing_runtime);
}

#[cfg(windows)]
#[test]
fn disassembler_changes_compile_link_and_archive_identities() {
    use super::msvc_context;

    let tree = tree("native arm64 disassembler");
    let bin = tree.0.join("bin/HostArm64/arm64");
    write_msvc_tool_bin(&bin, 0xaa64);
    let toolchain = Toolchain::new(
        &crate::config::Profile::named("iteration").unwrap(),
        false,
        false,
        crate::config::ArtifactKind::Executable,
    )
    .unwrap();
    let before = msvc_context(&toolchain, &bin, "aarch64").unwrap();
    std::fs::write(bin.join("msvcdis140.dll"), "new disassembler").unwrap();
    let after = msvc_context(&toolchain, &bin, "aarch64").unwrap();
    assert_ne!(before.compile_identity(), after.compile_identity());
    assert_ne!(before.link_identity(false), after.link_identity(false));
    assert_ne!(before.link_identity(true), after.link_identity(true));
}

#[test]
fn archive_recipe_includes_linker_component_content() {
    let tree = tree("archive linker component");
    let linker = tree.write("link.exe", "linker one");
    let archive = tree.write("lib.exe", "archive stub");
    let toolchain = Toolchain::new(
        &crate::config::Profile::named("iteration").unwrap(),
        false,
        false,
        crate::config::ArtifactKind::StaticLibrary,
    )
    .unwrap();
    let environment = BTreeMap::new();
    let before_files = snapshot_files([linker.clone(), archive.clone()]).unwrap();
    let before_refs = before_files.iter().collect::<Vec<_>>();
    let before = recipe(
        &toolchain,
        &environment,
        "archive",
        &before_refs,
        &[],
        &[],
        &["/NOLOGO"],
    );
    std::fs::write(linker, "linker two").unwrap();
    let after_files = snapshot_files([archive, tree.0.join("link.exe")]).unwrap();
    let after_refs = after_files.iter().collect::<Vec<_>>();
    let after = recipe(
        &toolchain,
        &environment,
        "archive",
        &after_refs,
        &[],
        &[],
        &["/NOLOGO"],
    );
    assert_ne!(before, after);
}

#[cfg(windows)]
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

#[cfg(windows)]
#[test]
fn dependency_alias_retarget_invalidates_resolution() {
    let tree = tree("dependency alias");
    let component = tree.write("cl.exe", "compiler");
    let first = tree.0.join("first");
    let second = tree.0.join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    std::fs::write(first.join("value.h"), "same bytes").unwrap();
    std::fs::write(second.join("value.h"), "same bytes").unwrap();
    let alias = tree.0.join("alias");
    junction(&first, &alias);
    let context = fake_context(&component, vec![alias.clone()]);
    let closure = make_closure(
        context.compile_identity(),
        BTreeSet::from([alias.join("value.h")]),
        &context.include_roots,
        Some(&component),
        false,
    )
    .unwrap();
    std::fs::remove_dir(&alias).unwrap();
    junction(&second, &alias);
    assert!(validate(&context, &closure).unwrap().is_none());
}

fn validate_context_for_test(context: &ToolchainContext) -> bool {
    if context.schema != CONTEXT_SCHEMA {
        return false;
    }
    validate_files(&context.components)
}

#[test]
fn static_analysis_handles_line_safe_pastes_pragmas_utf8_and_inactive_includes() {
    let root = tree("static_ok");
    let header_path = root.write("café.h", "#define VAL 7\n");
    let source = root.write(
        "unit.c",
        concat!(
            "#line 12 \"C:\\\\src\\\\café.zeo\"\n",
            "#include \"café.h\"\n",
            "#if 0\n#include \"missing.h\"\n#endif\n",
            "#define ZEO_FLOAT(BITS) static int zeo_f##BITS##_bits(void) { return VAL; }\n",
            "#define DECLARE_HANDLE(name) struct name##__; typedef struct name##__ *name\n",
            "_Pragma(\"pack(push, 8)\")\n",
            "__pragma(warning(push))\n",
            "ZEO_FLOAT(32)\n",
            "DECLARE_HANDLE(MY_HANDLE);\n",
        ),
    );
    let analysis = super::include_scan::analyze_file(&source).unwrap();
    let super::include_scan::FileStaticAnalysis::Static(data) = analysis else {
        panic!("expected static analysis");
    };
    let includes = &data.includes;
    assert_eq!(includes.len(), 2);
    assert_eq!(includes[0].path, PathBuf::from("café.h"));

    let source_dep = snapshot_files([source.clone()]).unwrap().pop().unwrap();
    let header_dep = snapshot_files([header_path]).unwrap().pop().unwrap();
    let mut scan_cache = std::collections::BTreeMap::new();
    let mut search_cache = std::collections::BTreeMap::new();
    let mut exists_cache = std::collections::BTreeMap::new();
    let proven = super::include_scan::prove_static_closure(
        &source_dep,
        &[header_dep],
        &[],
        &mut scan_cache,
        &mut search_cache,
        &mut exists_cache,
        None,
    )
    .unwrap();
    assert!(proven.is_some());
}

#[test]
fn static_analysis_rejects_dynamic_or_incomplete_closures() {
    let root = tree("static_dynamic");
    let single_dynamic = [
        ("has_inc.c", "#if __has_include(<stdio.h>)\n#endif\n"),
        ("macro_inc.c", "#define H \"a.h\"\n#include H\n"),
        ("alias.c", "#pragma include_alias(\"a.h\", \"b.h\")\n"),
        ("pragma_macro.c", "#define P \"pack(pop)\"\n_Pragma(P)\n"),
        (
            "pragma_alias.c",
            "_Pragma(\"include_alias(\\\"a.h\\\", \\\"b.h\\\")\")\n",
        ),
        ("parent.c", "#include \"../parent.h\"\n"),
    ];
    for (name, body) in single_dynamic {
        let path = root.write(name, body);
        let analysis = super::include_scan::analyze_file(&path).unwrap();
        assert!(
            matches!(analysis, super::include_scan::FileStaticAnalysis::Dynamic),
            "{name} should classify as Dynamic"
        );
    }

    let closure_rejected = [
        (
            "paste_if.c",
            "#define CAT(a, b) a##b\n#if CAT(__has_, include)(\"a.h\")\n#endif\n",
        ),
        (
            "paste_top.c",
            "#define CAT(a, b) a##b\nCAT(_Prag, ma)(\"pack(pop)\")\n",
        ),
        (
            "paste_second_order.c",
            "#define CAT(a, b) a##b\n#define CALL_C(x) C##x(__has_, include)\n#if CALL_C(AT)(\"a.h\")\n#endif\n",
        ),
    ];
    for (name, body) in closure_rejected {
        let path = root.write(name, body);
        let dep = snapshot_files([path]).unwrap().pop().unwrap();
        let mut scan_cache = std::collections::BTreeMap::new();
        let mut search_cache = std::collections::BTreeMap::new();
        let mut exists_cache = std::collections::BTreeMap::new();
        let proven = super::include_scan::prove_static_closure(
            &dep,
            &[],
            &[],
            &mut scan_cache,
            &mut search_cache,
            &mut exists_cache,
            None,
        )
        .unwrap();
        assert!(proven.is_none(), "{name} should fail static closure proof");
    }

    let raw = root.0.join("non_utf8.c");
    std::fs::write(&raw, [b'/', b'*', b' ', 0xff, b' ', b'*', b'/', b'\n']).unwrap();
    assert!(matches!(
        super::include_scan::analyze_file(&raw).unwrap(),
        super::include_scan::FileStaticAnalysis::Dynamic
    ));

    let unexplained = root.write("extra.h", "#define X 1\n");
    let main_c = root.write("unexplained.c", "int f(void) { return 0; }\n");
    let source_dep = snapshot_files([main_c]).unwrap().pop().unwrap();
    let header_dep = snapshot_files([unexplained]).unwrap().pop().unwrap();
    let mut scan_cache = std::collections::BTreeMap::new();
    let mut search_cache = std::collections::BTreeMap::new();
    let mut exists_cache = std::collections::BTreeMap::new();
    let proven = super::include_scan::prove_static_closure(
        &source_dep,
        &[header_dep],
        &[],
        &mut scan_cache,
        &mut search_cache,
        &mut exists_cache,
        None,
    )
    .unwrap();
    assert!(proven.is_none());
}

#[test]
fn depfile_closure_validates_implicit_sdk_settings() {
    let workspace = tree("depfile-sdk-settings");
    let source = workspace.write(
        "src/answer.c",
        "#include \"value.h\"\nint answer(void) { return VALUE; }\n",
    );
    let header = workspace.write("src/value.h", "#define VALUE 42\n");
    let settings = workspace.write("sdk/SDKSettings.json", "{\"Version\":\"27.3\"}\n");
    let context = fake_context(&settings, Vec::new());
    let source_dep = snapshot_files([source.clone()]).unwrap().pop().unwrap();
    let files = snapshot_files([header, settings.clone()]).unwrap();
    let sdk = files.iter().find(|file| file.path == settings).unwrap();
    let prove = |implicit| {
        super::include_scan::prove_depfile_closure(
            &source_dep,
            &files,
            &context.include_roots,
            DepfilePreprocessor::default(),
            &mut BTreeMap::new(),
            &mut BTreeMap::new(),
            implicit,
        )
        .unwrap()
    };
    assert!(prove(None).is_none());
    let (searches, absent, present) = prove(Some(sdk)).unwrap();
    let closure = DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files,
        searches,
        absent,
        present,
        compile_proof: Some(CompileProof::Depfile {
            source: source_dep,
            source_dir: identity(source.parent().unwrap()).unwrap(),
        }),
    };
    assert!(validate(&context, &closure).unwrap().is_some());
    workspace.write("sdk/SDKSettings.json", "{\"Version\":\"27.4\"}\n");
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[test]
fn depfile_closure_tracks_include_next_suffix_and_local_shadows() {
    let root = tree("depfile_next_shadow");
    let component = canonical(&root.write("clang", "compiler")).unwrap();
    let earlier_dir = root.0.join("earlier");
    std::fs::create_dir(&earlier_dir).unwrap();
    let sys_first = root.write("sys1/stdint.h", "#include_next <stdint.h>\n");
    let sys_second = root.write("sys2/stdint.h", "typedef int my_i32;\n");
    let sys_unused = root.write("sys2/unused.h", "#define UNUSED 1\n");
    let first_root = canonical(&root.0.join("sys1")).unwrap();
    let second_root = canonical(&root.0.join("sys2")).unwrap();
    let earlier_root = canonical(&earlier_dir).unwrap();

    let local_val = root.write("src/val.h", "#define VAL 42\n");
    let local_wrap = root.write("src/nested/wrap.h", "#include \"val.h\"\n");
    let source = root.write(
        "src/main.c",
        "#include <stdint.h>\n#include \"nested/wrap.h\"\nint main(void) { return VAL; }\n",
    );

    let mut context = fake_context(
        &component,
        vec![earlier_root, first_root.clone(), second_root.clone()],
    );
    context.driver = ToolchainDriver::Depfile(zeo_build::native::DriverKind::Clang);

    let source_dep = snapshot_files([source.clone()]).unwrap().pop().unwrap();
    let files =
        snapshot_files([sys_first.clone(), sys_second.clone(), local_val, local_wrap]).unwrap();
    let mut scan_cache = BTreeMap::new();
    let mut exists_cache = BTreeMap::new();
    let (searches, absent, present) = super::include_scan::prove_depfile_closure(
        &source_dep,
        &files,
        &context.include_roots,
        DepfilePreprocessor::default(),
        &mut scan_cache,
        &mut exists_cache,
        None,
    )
    .unwrap()
    .expect("depfile closure should validate across #include_next system headers");

    assert_eq!(searches.len(), 2);
    let closure = DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files,
        searches,
        absent,
        present,
        compile_proof: Some(CompileProof::Depfile {
            source: source_dep,
            source_dir: identity(source.parent().unwrap()).unwrap(),
        }),
    };

    let mut refs = [&closure];
    let baseline = super::validate_batch(&context, &refs).unwrap();
    assert!(baseline[0].is_some());

    // Editing an unused file under system roots preserves validation.
    std::fs::write(&sys_unused, "#define UNUSED 2\n").unwrap();
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_some());

    // Creating a local shadow beside nested/wrap.h invalidates.
    let local_shadow = root.write("src/nested/val.h", "#define VAL 7\n");
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_none());
    std::fs::remove_file(&local_shadow).unwrap();
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_some());

    // Prepending stdint.h into an earlier include root invalidates via SearchResolution.
    let sys_shadow = root.write("earlier/stdint.h", "/* shadow */\n");
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_none());
    std::fs::remove_file(&sys_shadow).unwrap();
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_some());

    // Editing a dynamic construct in a local header drops back to preprocessor proof.
    let dyn_source = root.write(
        "src/dyn.c",
        "#if __has_include(\"optional.h\")\n#endif\nint f(void) { return 0; }\n",
    );
    let dyn_dep = snapshot_files([dyn_source]).unwrap().pop().unwrap();
    let dyn_result = super::include_scan::prove_depfile_closure(
        &dyn_dep,
        &[snapshot_files([sys_second]).unwrap().pop().unwrap()],
        &context.include_roots,
        DepfilePreprocessor::default(),
        &mut scan_cache,
        &mut exists_cache,
        None,
    )
    .unwrap();
    assert!(dyn_result.is_none());
    let _ = &mut refs;
    let _ = sys_first;
}

#[test]
fn depfile_closure_scans_include_root_headers_and_tracks_has_include_next() {
    let root = tree("depfile_sys_scan");
    let component = canonical(&root.write("clang", "compiler")).unwrap();
    let earlier_dir = root.0.join("earlier");
    std::fs::create_dir(&earlier_dir).unwrap();
    let sys_first = root.write(
        "sys1/stdint.h",
        "#if __has_include_next(<stdint.h>)\n#include_next <stdint.h>\n#endif\n#if __has_include_next(<missing.h>)\n#define HAS_MISSING 1\n#endif\n#if 0 && __has_include_next(<present_only.h>)\n#endif\n",
    );
    let sys_second = root.write("sys2/stdint.h", "typedef int my_i32;\n");
    let present_only = root.write("sys2/present_only.h", "/* present witness */\n");
    let source = root.write(
        "src/main.c",
        "#include <stdint.h>\nint main(void) { return 0; }\n",
    );

    let mut context = fake_context(
        &component,
        vec![
            canonical(&earlier_dir).unwrap(),
            canonical(&root.0.join("sys1")).unwrap(),
            canonical(&root.0.join("sys2")).unwrap(),
        ],
    );
    context.driver = ToolchainDriver::Depfile(zeo_build::native::DriverKind::Clang);

    let source_dep = snapshot_files([source.clone()]).unwrap().pop().unwrap();
    let files = snapshot_files([sys_first.clone(), sys_second.clone()]).unwrap();
    let mut scan_cache = BTreeMap::new();
    let mut exists_cache = BTreeMap::new();
    let (searches, absent, present) = super::include_scan::prove_depfile_closure(
        &source_dep,
        &files,
        &context.include_roots,
        DepfilePreprocessor::default(),
        &mut scan_cache,
        &mut exists_cache,
        None,
    )
    .unwrap()
    .expect("valid __has_include_next and #include_next in system roots must prove");

    let closure = DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files: files.clone(),
        searches,
        absent,
        present,
        compile_proof: Some(CompileProof::Depfile {
            source: source_dep.clone(),
            source_dir: identity(source.parent().unwrap()).unwrap(),
        }),
    };
    let refs = [&closure];
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_some());

    // Appearing missing header in a later root invalidates __has_include_next(<missing.h>).
    let missing = root.write("sys2/missing.h", "#define MISSING 1\n");
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_none());
    std::fs::remove_file(&missing).unwrap();
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_some());

    // Deleting a non-depended present witness invalidates __has_include_next(<present_only.h>).
    std::fs::remove_file(&present_only).unwrap();
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_none());
    root.write("sys2/present_only.h", "/* present witness */\n");
    assert!(super::validate_batch(&context, &refs).unwrap()[0].is_some());

    // System header using __has_include must force preprocessor fallback.
    std::fs::write(
        &sys_first,
        "#if __has_include(\"optional.h\")\n#define VALUE 2\n#else\n#define VALUE 1\n#endif\n",
    )
    .unwrap();
    let mut uncached_scans = BTreeMap::new();
    let mut uncached_exists = BTreeMap::new();
    assert!(
        super::include_scan::prove_depfile_closure(
            &source_dep,
            &snapshot_files([sys_first]).unwrap(),
            &context.include_roots,
            DepfilePreprocessor::default(),
            &mut uncached_scans,
            &mut uncached_exists,
            None,
        )
        .unwrap()
        .is_none()
    );

    // MSVC static closure must reject #include_next / __has_include_next.
    let next_hdr = root.write("next/wrap.h", "#include_next <stdint.h>\n");
    let mut search_cache = BTreeMap::new();
    let mut msvc_exists = BTreeMap::new();
    assert!(
        super::include_scan::prove_static_closure(
            &source_dep,
            &snapshot_files([next_hdr]).unwrap(),
            &context.include_roots,
            &mut uncached_scans,
            &mut search_cache,
            &mut msvc_exists,
            None,
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn static_analysis_rejects_timestamp_and_trigraphs_and_pragma_taint() {
    let root = tree("static_soundness_edges");
    let direct_cases = [
        (
            "timestamp_direct.c",
            "const char *ts(void) { return __TIMESTAMP__; }\n",
        ),
        (
            "timestamp_define.c",
            "#define TS __TIMESTAMP__\nconst char *ts(void) { return TS; }\n",
        ),
        (
            "trigraph_comment_splice.c",
            "// comment ??/\n#if __has_include(\"opt.h\")\n#endif\n",
        ),
        (
            "trigraph_string_splice.c",
            "const char *s = \"??/\"\n#if __has_include(\"opt.h\")\n#endif\n;\n",
        ),
        (
            "trigraph_hash.c",
            "??=if __has_include(\"opt.h\")\n??=endif\n",
        ),
    ];
    for (name, body) in direct_cases {
        let path = root.write(name, body);
        assert!(
            matches!(
                super::include_scan::analyze_file(&path).unwrap(),
                super::include_scan::FileStaticAnalysis::Dynamic
            ),
            "{name} must classify as Dynamic"
        );
    }

    let pasted_cases = [
        (
            "timestamp_paste.c",
            "#define CAT(a, b) a##b\nconst char *ts(void) { return CAT(__TIME, STAMP__); }\n",
        ),
        (
            "timestamp_suffix_paste.c",
            "#define SUF(x) x##__\nconst char *ts(void) { return SUF(__TIMESTAMP); }\n",
        ),
        (
            "pragma_paste_alias.c",
            "#define CAT(a, b) a##b\n#pragma CAT(include, _alias)(\"a.h\", \"b.h\")\nint f(void) { return 0; }\n",
        ),
    ];
    for (name, body) in pasted_cases {
        let path = root.write(name, body);
        let dep = snapshot_files([path]).unwrap().pop().unwrap();
        let mut scan_cache = BTreeMap::new();
        let mut search_cache = BTreeMap::new();
        let mut exists_cache = BTreeMap::new();
        assert!(
            super::include_scan::prove_static_closure(
                &dep,
                &[],
                &[],
                &mut scan_cache,
                &mut search_cache,
                &mut exists_cache,
                None,
            )
            .unwrap()
            .is_none(),
            "{name} must reject static proof"
        );
        let mut depfile_scans = BTreeMap::new();
        let mut depfile_exists = BTreeMap::new();
        assert!(
            super::include_scan::prove_depfile_closure(
                &dep,
                &[],
                &[],
                DepfilePreprocessor::default(),
                &mut depfile_scans,
                &mut depfile_exists,
                None,
            )
            .unwrap()
            .is_none(),
            "{name} must reject depfile proof"
        );
    }
}

#[test]
fn synthesized_volatile_builtins_require_replay() {
    use super::include_scan::{
        FileStaticAnalysis, MacroOperands, analyze_dependency_bytes,
        apple_closure_has_tainted_uses, closure_has_tainted_uses, prove_macro_operands,
    };

    let probe = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let predefined = MacroOperands::from_dump(b"#define __STDC__ 1\n")
        .unwrap()
        .with_probe(&probe);

    for (fragment, tail) in [("__TIME", "STAMP"), ("__TI", "ME"), ("__DA", "TE")] {
        for (suffix, invocation) in [
            ("#define SUF(x) JOIN(x,__)\n", "SUF"),
            ("#define SUF(x) x ## __\n", "SUF"),
            (
                "#define SUF(x) x ## __\n#define FORWARD(x) SUF(x)\n",
                "FORWARD",
            ),
        ] {
            let source = format!(
                "#define JOIN(a,b) a ## b\n{suffix}\
                 #define MAKE(x) x ## {tail}\n\
                 const char *s = {invocation}(MAKE({fragment}));\n"
            );
            for apple in [false, true] {
                let analysis = analyze_dependency_bytes(source.as_bytes(), apple);
                assert!(matches!(analysis, FileStaticAnalysis::Static(_)));
                let analyses = [&analysis];
                if apple {
                    let operands = prove_macro_operands(&analyses, Some(&predefined));
                    assert!(
                        apple_closure_has_tainted_uses(&analyses, &operands),
                        "{source}"
                    );
                } else {
                    for msvc in [false, true] {
                        assert!(
                            closure_has_tainted_uses(&analyses, msvc, Some(&predefined)),
                            "msvc={msvc}: {source}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn written_identifier_paste_checks_the_expansion_and_its_other_references() {
    use super::include_scan::{analyze_dependency_bytes, closure_has_tainted_uses};

    let needs_replay = |source: &str| {
        closure_has_tainted_uses(
            &[&analyze_dependency_bytes(source.as_bytes(), false)],
            true,
            None,
        )
    };
    assert!(!needs_replay(
        "#define SUF(x) x ## __\nint SUF(handle) = 1;\n"
    ));
    assert!(!needs_replay(concat!(
        "#if STRICT\n",
        "#define DECLARE(name) struct name ## __; typedef struct name ## __ *name\n",
        "#else\n",
        "#define DECLARE(name) typedef void *name\n",
        "#endif\n",
        "DECLARE(Handle);\n",
    )));
    assert!(needs_replay(
        "#define SUF(x) x ## __\nconst char *s = SUF(__TIMESTAMP);\n"
    ));
    assert!(needs_replay(concat!(
        "#define SUF(x) x ## __\n",
        "#define ALIAS SUF\n",
        "const char *s = ALIAS(__TIMESTAMP);\n",
    )));
    assert!(needs_replay(concat!(
        "#define JOIN(a,b) a ## b\n",
        "#define CLOCK JOIN(__TI,ME__)\n",
        "#define SUF(x) x ## __ CLOCK\n",
        "const char *s = SUF(handle);\n",
    )));
    assert!(needs_replay(concat!(
        "#define JOIN(a,b) a ## b\n",
        "#define handle__ JOIN(__TI,ME__)\n",
        "#define SUF(x) x ## __\n",
        "const char *s = SUF(handle);\n",
    )));
}

#[test]
fn ambiguous_paste_token_spelling_requires_replay() {
    use super::include_scan::{FileStaticAnalysis, analyze_dependency_bytes};

    let stringize = "#define STR0(x) #x\n#define STR(x) STR0(x)\n";
    let cases = [
        format!(
            "{stringize}#define CAT(a,b) a ## b\nconst char *s = STR(CAT(1'a'__TIME,STAMP__));\n"
        ),
        format!(
            "{stringize}#define SUFFIX(x) x ## STAMP__\nconst char *s = STR(SUFFIX(1'a'__TIME));\n"
        ),
        concat!(
            "#define T(a,b) a ## b\n",
            "#define JOIN(a,b) a ## b\u{e9}\n",
            "#define Ab\u{e9} T(__TIME,STAMP__)\n",
            "const char *s = JOIN(A,X);\n",
        )
        .to_owned(),
        concat!(
            "#define T(a,b) a ## b\n",
            "#define JOIN(a,b) a ## b\\u00e9\n",
            "#define Ab\\u00e9 T(__TIME,STAMP__)\n",
            "const char *s = JOIN(A,X);\n",
        )
        .to_owned(),
        "#define JOIN(a,b) a ## b$part\nconst char *s = JOIN(A,X);\n".to_owned(),
        "int x = 1$d;\n".to_owned(),
        "int x = u8'a';\n".to_owned(),
        "int x = 'a\nint y;\n".to_owned(),
    ];
    for source in &cases {
        for apple in [false, true] {
            assert!(
                matches!(
                    analyze_dependency_bytes(source.as_bytes(), apple),
                    FileStaticAnalysis::Dynamic
                ),
                "apple={apple}: {source}"
            );
        }
    }

    let literals = "/* \u{e9} $ 'a' */ const char *s = \"\u{e9} $ 'a'\";\nint x = 'a' + L'\\'';\n";
    for apple in [false, true] {
        assert!(matches!(
            analyze_dependency_bytes(literals.as_bytes(), apple),
            FileStaticAnalysis::Static(_)
        ));
    }
}

#[test]
fn msvc_dollar_identifiers_keep_their_exact_paste_target() {
    use super::include_scan::prove_static_closure;

    let root = tree("msvc-dollar-identifiers");
    for (name, source, proven) in [
        (
            "annotation.c",
            concat!(
                "#define ANNOTATION(x) __$allowed_ ## x\n",
                "#define __$allowed_decl\n",
                "#define UNUSED_TOKENS(x) x\\t\n",
                "ANNOTATION(decl) int value;\n",
            ),
            true,
        ),
        (
            "timestamp.c",
            concat!(
                "#define CAT(a,b) a ## b\n",
                "#define A$stamp CAT(__TIME,STAMP__)\n",
                "const char *s = CAT(A,$stamp);\n",
            ),
            false,
        ),
        (
            "forwarded.c",
            concat!(
                "#define JOIN3(a,b,c) a ## b ## c\n",
                "#define $middle U + __has_\n",
                "#define FLAG(v) JOIN3(v,$middle,include(\"optional.h\"))\n",
                "#if FLAG(0)\n#endif\n",
            ),
            false,
        ),
        ("number.c", "int x = 1$d;\n", false),
        (
            "escape.c",
            "#define ESCAPE(x) x\\t\nint x = ESCAPE(1);\n",
            false,
        ),
    ] {
        let path = root.write(name, source);
        let source = snapshot_files([path]).unwrap().pop().unwrap();
        assert_eq!(
            prove_static_closure(
                &source,
                &[],
                &[],
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                None,
            )
            .unwrap()
            .is_some(),
            proven,
            "{name}"
        );
    }
}

#[test]
fn ambiguous_predefined_operands_do_not_prove_single_tokens() {
    use super::include_scan::{
        MacroOperands, analyze_dependency_bytes, apple_closure_has_tainted_uses,
        prove_macro_operands,
    };

    let analysis = analyze_dependency_bytes(
        b"#define JOIN(a,b) a ## b\n#define NUM(v) JOIN(v, SUFFIX)\nint x = NUM(1);\n",
        true,
    );
    let analyses = [&analysis];
    for (dump, replay) in [
        ("#define SUFFIX 1\n", false),
        ("#define SUFFIX 1'a'__TIME\n", true),
        ("#define SUFFIX 1$part\n", true),
        ("#define SUFFIX 1\\u00e9\n", true),
        ("#define SUFFIX 1\u{e9}\n", true),
        ("#define SUFFIX \u{a0}\n", true),
    ] {
        let predefined = MacroOperands::from_dump(dump.as_bytes()).unwrap();
        let proofs = prove_macro_operands(&analyses, Some(&predefined));
        assert_eq!(
            apple_closure_has_tainted_uses(&analyses, &proofs),
            replay,
            "{dump}"
        );
    }
    for dump in [
        "#define SUFFIX\u{e9} 1\n",
        "#define SUFFIX\\u00e9 1\n",
        "#define SUFFIX$part 1\n",
    ] {
        assert!(
            MacroOperands::from_dump(dump.as_bytes()).is_none(),
            "{dump}"
        );
    }
}

#[test]
fn written_multi_argument_paste_checks_the_concrete_rescan_target() {
    use super::include_scan::{
        analyze_dependency_bytes, apple_closure_has_tainted_uses, prove_macro_operands,
    };

    let header = analyze_dependency_bytes(
        b"#define INTERNAL_BAD_DEP_OLD_MSG(msg) _Pragma(msg)\n\
          #if SDK_VARIANT\n\
          #define AVAILABLE(intro, dep, msg) INTERNAL_ ## intro ## _DEP_ ## dep ## _MSG(msg)\n\
          #else\n\
          #define AVAILABLE(intro, dep, msg)\n\
          #endif\n\
          #define ALIAS AVAILABLE\n",
        true,
    );
    for (source, replay) in [
        ("int f(void) AVAILABLE(GOOD, OLD, \"message\");", false),
        ("int f(void) AVAILABLE(BAD, OLD, \"message\");", true),
        ("int f(void) ALIAS(BAD, OLD, \"message\");", true),
        ("int f(void) AVAILABLE(GOOD + BAD, OLD, \"message\");", true),
    ] {
        let source_analysis = analyze_dependency_bytes(source.as_bytes(), true);
        let analyses = [&header, &source_analysis];
        let proofs = prove_macro_operands(&analyses, None);
        assert_eq!(
            apple_closure_has_tainted_uses(&analyses, &proofs),
            replay,
            "{source}"
        );
    }
}

#[test]
fn quoted_include_under_late_include_root_invalidates_when_earlier_root_shadows() {
    let root = tree("late_root_quoted_shadow");
    let component = canonical(&root.write("cl.exe", "compiler")).unwrap();
    let early_dir = root.0.join("early");
    std::fs::create_dir(&early_dir).unwrap();
    let late_header = root.write("late/value.h", "#define VALUE 1\n");
    let source = root.write("src/main.c", "#include \"value.h\"\n");
    let context = fake_context(
        &component,
        vec![
            canonical(&early_dir).unwrap(),
            canonical(&root.0.join("late")).unwrap(),
        ],
    );
    let source_dep = snapshot_files([source.clone()]).unwrap().pop().unwrap();
    let files = snapshot_files([late_header]).unwrap();

    let mut scan_cache = BTreeMap::new();
    let mut search_cache = BTreeMap::new();
    let mut exists_cache = BTreeMap::new();
    let (searches, absent, present) = super::include_scan::prove_static_closure(
        &source_dep,
        &files,
        &context.include_roots,
        &mut scan_cache,
        &mut search_cache,
        &mut exists_cache,
        None,
    )
    .unwrap()
    .expect("late-root quoted include should prove");
    assert_eq!(searches.len(), 1);
    let static_closure = DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files: files.clone(),
        searches,
        absent,
        present,
        compile_proof: Some(CompileProof::Static {
            source: source_dep.clone(),
            source_dir: identity(source.parent().unwrap()).unwrap(),
        }),
    };
    assert!(validate(&context, &static_closure).unwrap().is_some());

    let mut depfile_scans = BTreeMap::new();
    let mut depfile_exists = BTreeMap::new();
    let (dep_searches, dep_absent, dep_present) = super::include_scan::prove_depfile_closure(
        &source_dep,
        &files,
        &context.include_roots,
        DepfilePreprocessor::default(),
        &mut depfile_scans,
        &mut depfile_exists,
        None,
    )
    .unwrap()
    .expect("depfile late-root quoted include should prove");
    let depfile_closure = DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files,
        searches: dep_searches,
        absent: dep_absent,
        present: dep_present,
        compile_proof: Some(CompileProof::Depfile {
            source: source_dep,
            source_dir: identity(source.parent().unwrap()).unwrap(),
        }),
    };
    assert!(validate(&context, &depfile_closure).unwrap().is_some());

    root.write("early/value.h", "#define VALUE 2\n");
    assert!(validate(&context, &static_closure).unwrap().is_none());
    assert!(validate(&context, &depfile_closure).unwrap().is_none());
}

#[test]
fn depfile_closure_detects_shadows_across_nested_include_roots() {
    let root = tree("nested_include_roots");
    let component = root.write("clang", "compiler");
    let header = root.write("include/fallback/value.h", "#define VALUE 1\n");
    let source = root.write("src/main.c", "#include <value.h>\n");
    let context = fake_context(
        &component,
        vec![root.0.join("include"), root.0.join("include/fallback")],
    );
    let source_dep = snapshot_files([source.clone()]).unwrap().pop().unwrap();
    let files = snapshot_files([header]).unwrap();
    let (searches, absent, present) = super::include_scan::prove_depfile_closure(
        &source_dep,
        &files,
        &context.include_roots,
        DepfilePreprocessor::default(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        None,
    )
    .unwrap()
    .unwrap();
    let closure = DependencyClosure {
        schema: CLOSURE_SCHEMA.into(),
        recipe: context.compile_recipe.clone(),
        files,
        searches,
        absent,
        present,
        compile_proof: Some(CompileProof::Depfile {
            source: source_dep,
            source_dir: identity(source.parent().unwrap()).unwrap(),
        }),
    };
    assert!(validate(&context, &closure).unwrap().is_some());

    root.write("include/value.h", "#define VALUE 2\n");
    assert!(validate(&context, &closure).unwrap().is_none());
}

#[test]
fn resolve_and_existence_probes_handle_directories_and_non_directory_ancestors() {
    let root = tree("probe_dir_enotdir");
    std::fs::create_dir_all(root.0.join("first/value.h")).unwrap();
    let second_file = root.write("second/value.h", "#define VALUE 1\n");
    let blocker = root.write("third/not_a_dir", "regular file");
    let roots = vec![
        identity(&root.0.join("first")).unwrap(),
        identity(&root.0.join("second")).unwrap(),
    ];
    let resolved = resolve(&roots, Path::new("value.h"))
        .unwrap()
        .expect("directory in earlier root must not block later regular file");
    assert_eq!(resolved.target, canonical(&second_file).unwrap());

    let blocked = blocker.join("nested.h");
    assert!(super::exec::validate_absent(std::slice::from_ref(&blocked)).unwrap());
    let mut exists_cache = BTreeMap::new();
    assert!(!super::include_scan::cached_path_is_file(&blocked, &mut exists_cache).unwrap());
    let third_roots = vec![
        identity(&root.0.join("third")).unwrap(),
        identity(&root.0.join("second")).unwrap(),
    ];
    let skipped_enotdir = resolve(&third_roots, Path::new("not_a_dir/nested.h")).unwrap();
    assert!(skipped_enotdir.is_none());
}

#[test]
fn pure_paste_helper_specialization_and_directive_code_separation() {
    let root = tree("paste_specialization");
    let helper_ok = root.write(
        "helper_ok.c",
        concat!(
            "#define JOIN3(a, b, c) a##b##c\n",
            "#define INTN_MAX(n) JOIN3(INT, n, _MAX)\n",
            "#define INT32_MAX 2147483647\n",
            "#if 1 == INTN_MAX(32)\n#endif\n",
        ),
    );
    let math_ok = root.write(
        "math_ok.c",
        concat!(
            "#define MATH(name, r) name##l##r\n",
            "extern void MATH(cos, 1)(void);\n",
        ),
    );
    let probe = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let predefined = super::MacroOperands::from_dump(b"#define __STDC__ 1\n")
        .map(|facts| facts.with_probe(&probe));
    for (name, path) in [("helper_ok", helper_ok), ("math_ok", math_ok)] {
        let dep = snapshot_files([path]).unwrap().pop().unwrap();
        let mut scan_cache = BTreeMap::new();
        let mut exists_cache = BTreeMap::new();
        assert!(
            super::include_scan::prove_depfile_closure(
                &dep,
                &[],
                &[],
                DepfilePreprocessor {
                    predefined: predefined.as_ref(),
                    ..Default::default()
                },
                &mut scan_cache,
                &mut exists_cache,
                None,
            )
            .unwrap()
            .is_some(),
            "{name} must prove statically"
        );
    }

    let rejected = [
        (
            "helper_probe",
            "#define JOIN3(a, b, c) a##b##c\n#define PROBE(x) JOIN3(__has_, x, e)\n#if PROBE(includ)(\"a.h\")\n#endif\n",
        ),
        (
            "helper_redef",
            "#define JOIN3(a, b, c) a##b##c\n#define INT __has_\n#define BAD(n) JOIN3(INT, n, e)\n#if BAD(includ)\n#endif\n",
        ),
        (
            "helper_wrap",
            "#define JOIN3(a, b, c) a##b##c\n#define WRAP(a, b, c) JOIN3(a, b, c)\n#if WRAP(__has_, includ, e)(\"a.h\")\n#endif\n",
        ),
        (
            "directive_in_if",
            "#define MATH(name, r) name##l##r\n#if MATH(__has_inc, ude)(\"a.h\")\n#endif\n",
        ),
        (
            "directive_in_pragma",
            "#define MATH(name, r) name##l##r\n#pragma MATH(include_a, ias)\n",
        ),
    ];
    for (name, body) in rejected {
        let path = root.write(&format!("{name}.c"), body);
        let dep = snapshot_files([path]).unwrap().pop().unwrap();
        let mut scan_cache = BTreeMap::new();
        let mut exists_cache = BTreeMap::new();
        assert!(
            super::include_scan::prove_depfile_closure(
                &dep,
                &[],
                &[],
                DepfilePreprocessor {
                    msvc_extensions: true,
                    ..Default::default()
                },
                &mut scan_cache,
                &mut exists_cache,
                None,
            )
            .unwrap()
            .is_none(),
            "{name} must reject static proof"
        );
    }

    let numeric_ok = root.write(
        "numeric_ok.c",
        concat!(
            "#define JOIN3(a, b, c) a##b##c\n",
            "#define INTN_MAX(n) JOIN3(INT, n, _MAX)\n",
            "#define __int_c_join(a, b) a ## b\n",
            "#define __int_c(v, suffix) __int_c_join(v, suffix)\n",
            "#define __int64_c_suffix L\n",
            "#ifdef USE_SUFFIX\n",
            "#define INT64_C(v) __int_c(v, __int64_c_suffix)\n",
            "#else\n",
            "#define INT64_C(v) v\n",
            "#endif\n",
            "#define INT64_MAX INT64_C(9223372036854775807)\n",
            "#if INT64_MAX == INTN_MAX(64)\n#endif\n",
            "long val(void) { return INT64_C(1); }\n",
        ),
    );
    let ok_dep = snapshot_files([numeric_ok]).unwrap().pop().unwrap();
    let probe = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let predefined = super::MacroOperands::from_dump(b"#define __STDC__ 1\n")
        .map(|facts| facts.with_probe(&probe));
    let mut ok_scans = BTreeMap::new();
    let mut ok_exists = BTreeMap::new();
    assert!(
        super::include_scan::prove_depfile_closure(
            &ok_dep,
            &[],
            &[],
            DepfilePreprocessor {
                predefined: predefined.as_ref(),
                ..Default::default()
            },
            &mut ok_scans,
            &mut ok_exists,
            None,
        )
        .unwrap()
        .is_some(),
        "numeric literal prefix paste calls must remain statically provable"
    );

    let numeric_rejected = [
        (
            "numeric_ident_arg",
            concat!(
                "#define __int_c_join(a, b) a ## b\n",
                "#define __int_c(v, suffix) __int_c_join(v, suffix)\n",
                "#define INT64_C(v) __int_c(v, L)\n",
                "long val(void) { return INT64_C(FOO); }\n",
            ),
        ),
        (
            "numeric_tainted_callee",
            concat!(
                "#define BAD(x) _Pragma(P)\n",
                "int f(void) { return BAD(1); }\n",
            ),
        ),
        (
            "numeric_mixed_dual_branch",
            concat!(
                "#ifdef A\n",
                "#define MIXED_C(v) _Pragma(v)\n",
                "#else\n",
                "#define MIXED_C(v) v\n",
                "#endif\n",
                "int f(void) { return MIXED_C(1); }\n",
            ),
        ),
        (
            "numeric_tainted_suffix",
            concat!(
                "#define CAT(a, b) a##b\n",
                "#define BAD_SUF CAT(_Prag, ma)(\"pack(pop)\")\n",
                "#define __int_c_join(a, b) a ## b\n",
                "#define __int_c(v, suffix) __int_c_join(v, suffix)\n",
                "#define WRAP(v) __int_c(v, BAD_SUF)\n",
                "#if WRAP(1)\n#endif\n",
            ),
        ),
    ];
    for (name, body) in numeric_rejected {
        let path = root.write(&format!("{name}.c"), body);
        let dep = snapshot_files([path]).unwrap().pop().unwrap();
        let mut scan_cache = BTreeMap::new();
        let mut exists_cache = BTreeMap::new();
        assert!(
            super::include_scan::prove_depfile_closure(
                &dep,
                &[],
                &[],
                DepfilePreprocessor {
                    msvc_extensions: true,
                    ..Default::default()
                },
                &mut scan_cache,
                &mut exists_cache,
                None,
            )
            .unwrap()
            .is_none(),
            "{name} must reject static proof"
        );
    }
}
