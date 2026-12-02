use super::inspect::{CachedInspection, InspectionPayload};
use super::render_zeo::zeo_parameter_names;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn signature(params: &[&str], const_method: bool) -> CppSignature {
    CppSignature {
        params: params.iter().map(|param| (*param).into()).collect(),
        const_method,
    }
}

#[test]
fn matches_canonical_overloads_and_only_adapts_supplied_parameters() {
    isolate_clang_test!(matches_canonical_overloads_and_only_adapts_supplied_parameters);
    let root = std::env::temp_dir().join(format!(
        "zeo-cpp-overloads-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    let header = root.join("overloads.hpp");
    std::fs::write(
        &header,
        r"
        namespace api {
        using Number = int;
        inline int choose(Number n) noexcept { return n; }
        inline int choose(double n) noexcept { return static_cast<int>(n); }
        int choose(int n, void (*callback)());
        }
        namespace api {
        inline int choose(int n, void (*callback)() = nullptr) { return n; }
        }
        inline int prefix(int n, void (*callback)() = nullptr) { return n; }
        namespace api { int late(int n, int extra, void (*callback)() = nullptr); }
        namespace api { inline int late(int n, int extra = 4, void (*callback)()) { return n + extra; } }
        inline int array(const int values[2]) noexcept { return values[0]; }
        inline int variadic(int, ...) { return 1; }
        inline int ambiguous(int, int = 0) { return 1; }
        inline int ambiguous(int, double = 0) { return 2; }
        inline int missing(int, double) { return 0; }
        struct View {
            int at(int) noexcept { return 1; }
            int at(int) const noexcept { return 2; }
            int operator()() const noexcept { return 3; }
            int operator()(int n) const noexcept { return n; }
        };
        ",
    )
    .unwrap();
    let request = |name: &str, params: &[&str]| SelectionRequest {
        signature: Some(signature(params, false)),
        ..SelectionRequest::from(name)
    };
    let class = SelectionRequest {
        members: Some(
            [
                ("at", "mutable", &["int"][..], false),
                ("at", "readonly", &["int"][..], true),
                ("operator()", "zero", &[][..], false),
                ("operator()", "one", &["int"][..], true),
            ]
            .into_iter()
            .map(|(name, alias, params, const_method)| MemberRequest {
                name: name.into(),
                alias: Some(alias.into()),
                signature: Some(signature(params, const_method)),
            })
            .collect(),
        ),
        ..SelectionRequest::from("View")
    };
    let found = match inspect(
        &header,
        &[
            request("api::choose", &["const api::Number"]),
            request("prefix", &["int"]),
            request("array", &["int const*"]),
            class,
            request("api::late", &["int"]),
        ],
        &[],
    ) {
        Err(error) if error.contains("requires libclang") => {
            std::fs::remove_dir_all(&root).unwrap();
            return;
        }
        result => result.unwrap(),
    };
    let Declaration::Functions(chosen) = &found[0] else {
        panic!("{found:?}")
    };
    assert_eq!(chosen[0].parameters, [ValueType::Signed(32)]);
    assert!(!chosen[0].may_throw);
    let Declaration::Functions(prefix) = &found[1] else {
        panic!("{found:?}")
    };
    assert_eq!(prefix[0].parameters, [ValueType::Signed(32)]);
    assert_eq!(
        prefix[0].overload.as_ref().unwrap().canonical_params.len(),
        2
    );
    let Declaration::Class(view) = &found[3] else {
        panic!("{found:?}")
    };
    assert_eq!(
        view.methods
            .iter()
            .map(|method| method.const_method)
            .collect::<Vec<_>>(),
        [false, true, true, true],
    );
    for (name, params, message) in [
        ("variadic", &["int"][..], "variadic"),
        ("ambiguous", &["int"][..], "ambiguous"),
        ("missing", &["int"][..], "no C++ overload matches"),
        ("prefix", &["BadType"][..], "invalid C++ signature"),
        ("prefix", &["int", "void (*)()"][..], "unsupported C++ type"),
    ] {
        let error = inspect(&header, &[request(name, params)], &[]).unwrap_err();
        assert!(error.contains(message), "{error}");
    }
    let cache = root.join("cache");
    std::fs::create_dir(&cache).unwrap();
    let int = inspect_cached(&header, &[request("api::choose", &["int"])], &[], &cache).unwrap();
    let double =
        inspect_cached(&header, &[request("api::choose", &["double"])], &[], &cache).unwrap();
    assert_ne!(int.identity, double.identity);
    assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 2);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn operator_names_and_explicit_signatures_are_distinct() {
    let (unit, errors) = crate::syntax::parse_recover(
        r#"cpp import api from "api.hpp" {
            View {
                operator() as by_name;
                operator()() as zero;
                operator()(void) const as const_zero;
                operator()(int) const as const_one;
            }
        }"#,
    );
    assert!(errors.is_empty());
    let members = unit.cpp_imports[0].selections[0].members.as_ref().unwrap();
    assert!(
        members
            .iter()
            .all(|member| member.name.text == "operator()")
    );
    assert_eq!(members[0].signature, None);
    assert_eq!(members[1].signature, Some(signature(&[], false)));
    assert_eq!(members[2].signature, Some(signature(&[], true)));
    assert_eq!(members[3].signature, Some(signature(&["int"], true)));
}

fn test_binding(symbol: &str) -> Binding {
    let header = PathBuf::from("demo.hpp");
    Binding {
        header: header.clone(),
        cxx_name: format!("demo::{symbol}"),
        link_name: symbol.into(),
        function: Function {
            name: symbol.into(),
            zeo_alias: None,
            result: ValueType::Signed(32),
            parameters: vec![],
            parameter_names: vec![],
            static_method: false,
            const_method: false,
            may_throw: false,
            overload: None,
            usr: None,
            location: Location {
                path: header,
                line: 1,
                column: 1,
            },
        },
        include_dirs: vec![],
        standard: "c++17".into(),
        defines: BTreeMap::new(),
        operation: None,
        import_digest: "first".into(),
        exceptions: ExceptionPolicy::default(),
    }
}

#[test]
fn batches_wrappers_and_deduplicates_symbols_and_digests() {
    let plain = test_binding("zcpp_plain");
    let mut throwing = test_binding("zcpp_throwing");
    throwing.function.may_throw = true;
    let mut constructor = test_binding("zcpp_construct");
    constructor.operation = Some(ClassOperation::Constructor("demo::Box".into()));
    let mut release = test_binding("zcpp_release");
    release.operation = Some(ClassOperation::Release("demo::Box".into()));
    let mut duplicate = plain.clone();
    duplicate.import_digest = "second".into();
    let bindings = [throwing, duplicate, constructor, release, plain];
    let groups = group_adapters(&bindings).unwrap();
    let [group] = groups.as_slice() else {
        panic!("expected one adapter group, got {}", groups.len());
    };
    assert_eq!(group.import_digests, ["first", "second"]);
    let source = adapter_unit(&group.bindings).unwrap();
    assert_eq!(source.matches("#include").count(), 6);
    for include in ["cstdint", "cstddef", "exception", "new", "type_traits"] {
        assert_eq!(source.matches(&format!("#include <{include}>")).count(), 1);
    }
    assert_eq!(source.matches("#include \"").count(), 1);
    assert_eq!(source.matches("extern \"C\"").count(), 4);
    for symbol in [
        "zcpp_construct",
        "zcpp_plain",
        "zcpp_release",
        "zcpp_throwing",
    ] {
        assert_eq!(source.matches(&format!(" {symbol}(")).count(), 1);
    }
    assert!(source.contains("struct zcpp_outcome_zcpp_construct"));
    assert!(source.contains("struct zcpp_outcome_zcpp_throwing"));
    let reversed = bindings.into_iter().rev().collect::<Vec<_>>();
    let reversed_groups = group_adapters(&reversed).unwrap();
    assert_eq!(adapter_unit(&reversed_groups[0].bindings).unwrap(), source);
}

#[test]
fn separates_adapter_groups_by_header_and_compiler_settings() {
    let mut other_header = test_binding("zcpp_other_header");
    other_header.header = "other.hpp".into();
    let mut other_standard = test_binding("zcpp_other_standard");
    other_standard.standard = "c++20".into();
    let mut other_defines = test_binding("zcpp_other_defines");
    other_defines.defines.insert("FEATURE".into(), "1".into());
    let mut include_order = test_binding("zcpp_include_order");
    include_order.include_dirs = vec!["first".into(), "second".into()];
    let mut reversed_order = test_binding("zcpp_reversed_order");
    reversed_order.include_dirs = vec!["second".into(), "first".into()];
    let bindings = [
        test_binding("zcpp_plain"),
        other_header,
        other_standard,
        other_defines,
        include_order,
        reversed_order,
    ];
    let groups = group_adapters(&bindings).unwrap();
    assert_eq!(groups.len(), bindings.len());
    assert!(groups.iter().all(|group| group.bindings.len() == 1));
    assert!(adapter_unit(&[]).is_err());
    assert!(adapter_unit(&[&bindings[0], &bindings[1]]).is_err());
    let single = adapter(&bindings[0]).unwrap();
    assert_eq!(single.matches("#include").count(), 3);
}

#[test]
fn rejects_one_adapter_symbol_under_different_compiler_settings() {
    let plain = test_binding("zcpp_plain");
    let mut conflicting = plain.clone();
    conflicting.defines.insert("FEATURE".into(), "1".into());
    let result = group_adapters(&[plain, conflicting]).err().unwrap();
    assert!(result.contains("'zcpp_plain' is imported with different compiler settings"));
}

#[test]
fn parses_clang_make_dependency_escapes() {
    assert_eq!(
        parse_depfile(b"zeo: shim.c \\\r\n folder/with\\ space/\\#$$file.h\n").unwrap(),
        [
            PathBuf::from("shim.c"),
            PathBuf::from("folder/with space/#$file.h")
        ]
    );
    #[cfg(windows)]
    assert_eq!(
        parse_depfile(br"zeo: C:\work\nested\shim.c").unwrap(),
        [PathBuf::from(r"C:\work\nested\shim.c")]
    );
}

#[test]
fn resolves_headers_in_declared_order() {
    let root = std::env::temp_dir().join(format!(
        "zeo-cpp-headers-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let source = root.join("src/main.zeo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("native")).unwrap();
    std::fs::write(root.join("native/demo.hpp"), "").unwrap();
    let paths = [PathBuf::from("native")];
    assert_eq!(
        resolve_header(&root, &source, "demo.hpp", &paths).unwrap(),
        root.join("native/demo.hpp")
    );
    assert!(resolve_header(&root, &source, "../demo.hpp", &paths).is_err());
    assert!(
        resolve_header(&root, &source, "missing.hpp", &paths)
            .unwrap_err()
            .contains("not found")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn inspects_selected_overloads_and_public_class_methods() {
    isolate_clang_test!(inspects_selected_overloads_and_public_class_methods);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-import-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&header, "namespace demo {\nint answer(int value) noexcept;\nint answer(double scale);\nclass Accumulator { public: explicit Accumulator(int initial) noexcept; int add(int amount) const noexcept; static int scaled(double scale); ~Accumulator() noexcept; private: void hidden(); };\nvoid unsupported(int (*callback)(int));\n}\n").unwrap();
    let found = inspect(
        &header,
        &["demo::answer".into(), "demo::Accumulator".into()],
        &[],
    );
    let found = match found {
        Err(error) if error.contains("requires libclang") => {
            assert!(error.contains("LIBCLANG_PATH"), "{error}");
            assert_eq!(
                inspect(&header, &["demo::answer".into()], &[]).unwrap_err(),
                error
            );
            let _ = std::fs::remove_file(&header);
            return;
        }
        other => other.unwrap(),
    };
    let Declaration::Functions(overloads) = &found[0] else {
        panic!("expected function overloads: {found:?}");
    };
    assert_eq!(overloads.len(), 2);
    assert!(overloads.iter().any(|function| !function.may_throw));
    assert!(overloads.iter().any(|function| function.may_throw));
    assert!(
        overloads
            .iter()
            .any(|function| function.parameter_names == ["value"])
    );
    assert!(
        overloads
            .iter()
            .any(|function| function.parameter_names == ["scale"])
    );
    let Declaration::Class(class) = &found[1] else {
        panic!("expected class: {found:?}");
    };
    assert_eq!(class.constructors.len(), 1);
    assert_eq!(class.constructors[0].parameter_names, ["initial"]);
    assert_eq!(class.methods.len(), 2);
    assert!(
        class
            .methods
            .iter()
            .any(|method| method.parameter_names == ["amount"])
    );
    assert!(class.methods.iter().any(|method| method.const_method));
    assert!(class.methods.iter().any(|method| method.static_method));
    assert!(class.destructor);
    assert_eq!(class.location.line, 4);
    let missing = inspect(&header, &["demo::missing".into()], &[]).unwrap_err();
    assert!(missing.contains("not found"), "{missing}");
    let unsupported = inspect(&header, &["demo::unsupported".into()], &[]).unwrap_err();
    assert!(
        unsupported.contains("unsupported C++ type 'int (*)(int)'"),
        "{unsupported}"
    );
    assert!(
        unsupported.contains(&header.display().to_string()),
        "{unsupported}"
    );
    let _ = std::fs::remove_file(&header);
}

#[test]
fn invalid_or_conflicting_header_names_get_unique_fallbacks() {
    let function = Function {
        zeo_alias: None,
        name: "example".into(),
        result: ValueType::Void,
        parameters: vec![ValueType::Signed(32); 7],
        parameter_names: vec![
            String::new(),
            "p0".into(),
            "fn".into(),
            "self".into(),
            "outcome".into(),
            "amount".into(),
            "amount".into(),
        ],
        static_method: false,
        const_method: false,
        may_throw: true,
        overload: None,
        usr: None,
        location: Location {
            path: PathBuf::new(),
            line: 0,
            column: 0,
        },
    };
    let names = zeo_parameter_names(&function, true);
    assert_eq!(names, ["p0_", "p0", "p2", "p3", "p4", "amount", "p6"]);
}

#[test]
fn inspects_explicit_function_and_class_specializations() {
    isolate_clang_test!(inspects_explicit_function_and_class_specializations);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-templates-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&header, "namespace demo {\ntemplate<class T> T twice(T value) noexcept { return value + value; }\ntemplate<> int twice<int>(int value) noexcept { return value + value; }\ntemplate<class T> struct Box { T get() const noexcept; };\ntemplate<> struct Box<int> { int get() const noexcept; };\n}\n").unwrap();
    let found = inspect(
        &header,
        &["demo::twice<int>".into(), "demo::Box<int>".into()],
        &[],
    );
    if found
        .as_ref()
        .is_err_and(|error| error.contains("requires libclang"))
    {
        let _ = std::fs::remove_file(&header);
        return;
    }
    let found = found.unwrap();
    assert!(matches!(&found[0], Declaration::Functions(functions) if functions.len() == 1));
    assert!(matches!(&found[1], Declaration::Class(class) if class.methods.len() == 1));
    let _ = std::fs::remove_file(&header);
}

#[test]
fn inspects_implicit_class_template_specialization() {
    isolate_clang_test!(inspects_implicit_class_template_specialization);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-implicit-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&header, "namespace demo { template<class T> struct Box { Box(T value) : value(value) {} T get() const noexcept { return value; } T value; }; }\n").unwrap();
    let found = inspect(&header, &["demo::Box<int>".into()], &[]);
    if found
        .as_ref()
        .is_err_and(|error| error.contains("requires libclang"))
    {
        std::fs::remove_file(&header).unwrap();
        return;
    }
    let found = found.unwrap();
    assert!(
        matches!(&found[0], Declaration::Class(class) if class.constructors.len() == 1 && class.constructors[0].parameters == [ValueType::Signed(32)] && class.methods.len() == 1 && class.methods[0].result == ValueType::Signed(32))
    );
    std::fs::write(
        &header,
        "namespace demo { template<class T> struct Box { T get() const; T get(int) const; }; }\n",
    )
    .unwrap();
    let error = inspect(&header, &["demo::Box<int>".into()], &[]).unwrap_err();
    assert!(
        error.contains("unsupported or ambiguous") && error.contains("get"),
        "{error}"
    );
    std::fs::remove_file(&header).unwrap();
}

#[test]
fn resolves_dependent_signatures_with_cpp_value_arguments() {
    isolate_clang_test!(resolves_dependent_signatures_with_cpp_value_arguments);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-value-args-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(
        &header,
        r"
        template<auto N> struct Tag {};
        template<class T, auto N> struct Sized;
        template<class T, auto N> struct Sized<T*, N> {
            Sized(Tag<N>* size, T value);
            virtual T read() const noexcept;
        };
        template<class T, auto N, bool = true> struct Wide {
            Wide(Tag<N>* size, T value);
        };
        ",
    )
    .unwrap();
    let limit = "18446744073709551615ULL";
    let found = inspect(
        &header,
        &[
            "Sized<int*,-3>".into(),
            SelectionRequest {
                members: Some(vec![MemberRequest {
                    name: "new".into(),
                    alias: None,
                    signature: Some(signature(&[&format!("Tag<{limit}>*"), "long long"], false)),
                }]),
                ..SelectionRequest::from(format!("Wide<long long,{limit}>").as_str())
            },
        ],
        &[],
    );
    std::fs::remove_file(&header).unwrap();
    if found
        .as_ref()
        .is_err_and(|error| error.contains("requires libclang"))
    {
        return;
    }
    let found = found.unwrap();
    for (decl, bits) in found.iter().zip([32, 64]) {
        let Declaration::Class(class) = decl else {
            panic!("expected an implicit class specialization");
        };
        assert!(class.owned);
        assert_eq!(class.constructors.len(), 1);
        assert_eq!(class.constructors[0].parameters[1], ValueType::Signed(bits));
    }
    assert!(matches!(&found[0], Declaration::Class(class) if class.methods[0].const_method));
}

#[test]
fn resolves_concrete_class_templates_and_c_typedefs() {
    isolate_clang_test!(resolves_concrete_class_templates_and_c_typedefs);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-concrete-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(
        &header,
        r"
        namespace demo {
        template<class T, class U = T> struct PairBox {
            using result_type = U;
            PairBox(const T first, result_type second);
            result_type get(result_type) const noexcept;
            result_type get(double) const = delete;
        };
        using UsedAlias = PairBox<int>;
        struct Holder { UsedAlias field; };
        template<class T> struct SpecBox { void primary_only(); };
        template<class T> struct SpecBox<T*> {
            SpecBox(const T value);
            T get(const T) const noexcept;
        private:
            T get(double) const;
        };
        using PSpecPtrAlias = SpecBox<int*>;
        template<class T, class U = int> struct Specialized {};
        template<> struct Specialized<int> { long long get() const noexcept; };
        typedef struct { int get() const noexcept; } AnonTypedef;
        struct Scope {
            template<class T> struct NestedBox {
                NestedBox(T value);
                T get() const noexcept;
            };
        };
        using NestedAlias = Scope::NestedBox<int>;
        }
        ",
    )
    .unwrap();
    let names = [
        "demo::UsedAlias",
        "demo::PairBox<int>",
        "demo::SpecBox<int*>",
        "demo::PSpecPtrAlias",
        "demo::Specialized<int>",
        "demo::AnonTypedef",
        "demo::NestedAlias",
    ];
    let found = inspect(&header, &names.map(SelectionRequest::from), &[]);
    std::fs::remove_file(&header).unwrap();
    if found
        .as_ref()
        .is_err_and(|error| error.contains("requires libclang"))
    {
        return;
    }
    for (index, declaration) in found.unwrap().iter().enumerate() {
        let Declaration::Class(class) = declaration else {
            panic!("expected a class for {}", names[index]);
        };
        assert_eq!(class.methods.len(), 1, "{}", names[index]);
        assert!(class.methods[0].name.ends_with("::get"));
        assert_eq!(
            class.methods[0].result,
            ValueType::Signed(if index == 4 { 64 } else { 32 })
        );
        match index {
            0 | 1 => assert_eq!(
                class.constructors[0].parameters,
                [ValueType::Signed(32), ValueType::Signed(32)]
            ),
            2 | 3 | 6 => assert_eq!(class.constructors[0].parameters, [ValueType::Signed(32)]),
            _ => assert!(class.implicit_default_ctor),
        }
    }
}

#[test]
fn concurrent_cpp_imports_keep_declarations_consistent() {
    isolate_clang_test!(concurrent_cpp_imports_keep_declarations_consistent);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-parallel-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(
        &header,
        "namespace demo { int twice(int value) noexcept { return value + value; } }\n",
    )
    .unwrap();
    let sample = inspect(&header, &["demo::twice".into()], &[]);
    if sample
        .as_ref()
        .is_err_and(|error| error.contains("requires libclang"))
    {
        let _ = std::fs::remove_file(&header);
        return;
    }
    let sample = sample.unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let header = &header;
            let sample = &sample;
            scope.spawn(move || {
                for _ in 0..5 {
                    assert_eq!(
                        inspect(header, &["demo::twice".into()], &[]).unwrap(),
                        *sample
                    );
                }
            });
        }
    });
    let _ = std::fs::remove_file(&header);
}

#[test]
fn concurrent_cached_cpp_imports_rebuild_after_header_edit() {
    isolate_clang_test!(concurrent_cached_cpp_imports_rebuild_after_header_edit);
    let root = std::env::temp_dir().join(format!(
        "zeo-cpp-parallel-cache-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let cache = root.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let header = root.join("api.hpp");
    let included = root.join("detail.hpp");
    std::fs::write(&header, "#include \"detail.hpp\"\n").unwrap();
    let names = ["demo::answer".into()];
    for ty in ["int", "long long"] {
        std::fs::write(
            &included,
            format!("namespace demo {{ {ty} answer() noexcept; }}\n"),
        )
        .unwrap();
        let expected = if ty == "int" { 32 } else { 64 };
        let first = inspect_cached(&header, &names, &[], &cache);
        if first
            .as_ref()
            .is_err_and(|error| error.contains("requires libclang"))
        {
            std::fs::remove_dir_all(&root).unwrap();
            return;
        }
        first.unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let header = &header;
                let cache = &cache;
                let names = &names;
                scope.spawn(move || {
                    for _ in 0..5 {
                        let result = inspect_cached(header, names, &[], cache).unwrap();
                        assert!(matches!(&result.declarations[0], Declaration::Functions(functions) if functions[0].result == ValueType::Signed(expected)));
                    }
                });
            }
        });
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cached_import_tracks_transitive_headers_and_corruption() {
    isolate_clang_test!(cached_import_tracks_transitive_headers_and_corruption);
    let root = std::env::temp_dir().join(format!(
        "zeo-cpp-cache-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let cache = root.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let header = root.join("api.hpp");
    let included = root.join("detail.hpp");
    std::fs::write(&header, "#include \"detail.hpp\"\n").unwrap();
    std::fs::write(&included, "namespace demo { int answer() noexcept; }\n").unwrap();
    let names = ["demo::answer".into()];
    let first = inspect_cached(&header, &names, &[], &cache);
    if first
        .as_ref()
        .is_err_and(|error| error.contains("requires libclang"))
    {
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    let first = first.unwrap();
    assert!(
        matches!(&first.declarations[0], Declaration::Functions(functions) if functions[0].result == ValueType::Signed(32))
    );
    let reused = inspect_cached(&header, &names, &[], &cache).unwrap();
    assert_eq!(reused.declarations, first.declarations);
    assert_eq!(reused.identity, first.identity);
    let path = std::fs::read_dir(&cache)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut saved: CachedInspection =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.schema, super::inspect::INSPECTION_SCHEMA);
    saved.schema -= 1;
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    inspect_cached(&header, &names, &[], &cache).unwrap();
    let rebuilt: CachedInspection = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(rebuilt.schema, super::inspect::INSPECTION_SCHEMA);
    let payload: InspectionPayload = serde_json::from_str(&saved.payload).unwrap();
    assert!(payload.dependencies.contains_key(&included));
    std::fs::write(
        &included,
        "namespace demo { long long answer() noexcept; }\n",
    )
    .unwrap();
    let changed = inspect_cached(&header, &names, &[], &cache).unwrap();
    assert!(
        matches!(&changed.declarations[0], Declaration::Functions(functions) if functions[0].result == ValueType::Signed(64))
    );
    std::fs::write(&path, b"corrupt").unwrap();
    assert_eq!(
        inspect_cached(&header, &names, &[], &cache)
            .unwrap()
            .declarations,
        changed.declarations
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn selects_members_without_binding_unrelated_declarations() {
    isolate_clang_test!(selects_members_without_binding_unrelated_declarations);
    let root = std::env::temp_dir().join(format!(
        "zeo-cpp-selected-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).unwrap();
    let header = root.join("api.hpp");
    std::fs::write(
        &header,
        r"
        struct Unsupported {};
        template<class T> struct Box {
            explicit Box(T n) : value(n) {}
            Box(const Box&) = default;
            Box(Box&&) = default;
            Box& operator=(const Box&) = default;
            T get() const noexcept { return value; }
            T operator()() const noexcept { return value; }
            T operator()(T n) const noexcept { return n; }
            Unsupported overloaded(int);
            Unsupported overloaded(double);
            const T value;
            static constexpr T KIND = 7;
        private:
            int hidden();
        };
        using IntBox = Box<int>;
        class Handle {
            Handle();
        public:
            int read() const noexcept;
        };
        struct Regular {
            Regular() = default;
            Regular(const Regular&) = default;
            Regular(Regular&&) = default;
            Regular(double) = delete;
            Regular& operator=(const Regular&) = default;
            int read() const noexcept;
            Unsupported read(int) = delete;
        };
        struct Abstract {
            Abstract(int);
            virtual int read() const = 0;
        private:
            virtual void hidden();
        };
        template<class T> struct AbstractBox { virtual T read() const = 0; };
    ",
    )
    .unwrap();

    let select = |name: &str, members: &[(&str, Option<&str>)]| {
        inspect(
            &header,
            &[SelectionRequest {
                alias: None,
                value_struct: false,
                name: name.into(),
                macro_constant: false,
                signature: None,
                members: Some(
                    members
                        .iter()
                        .map(|(name, alias)| MemberRequest {
                            name: (*name).into(),
                            alias: alias.map(str::to_owned),
                            signature: None,
                        })
                        .collect(),
                ),
            }],
            &[],
        )
    };
    for name in ["Box<int>", "IntBox"] {
        let result = select(
            name,
            &[
                ("new", None),
                ("operator()", Some("next")),
                ("value", Some("number")),
                ("KIND", None),
            ],
        );
        if result
            .as_ref()
            .is_err_and(|error| error.contains("requires libclang"))
        {
            std::fs::remove_dir_all(&root).unwrap();
            return;
        }
        let result = result.unwrap();
        let Declaration::Class(class) = &result[0] else {
            panic!("expected class {name}")
        };
        assert!(class.owned);
        assert_eq!(class.constructors[0].parameters, [ValueType::Signed(32)]);
        assert_eq!(class.methods[0].zeo_alias.as_deref(), Some("next"));
        assert!(class.methods[0].parameters.is_empty());
        assert!(class.fields[0].0.readonly);
        assert_eq!(class.fields[0].1.as_deref(), Some("number"));
        assert_eq!(class.constants[0].1.value, "7");
    }
    for name in ["Handle", "Abstract", "AbstractBox<int>"] {
        let handle = select(name, &[("read", Some("chosen"))]).unwrap();
        assert!(
            matches!(&handle[0], Declaration::Class(class) if !class.owned
            && class.methods[0].zeo_alias.as_deref() == Some("chosen"))
        );
    }
    for (name, member, reason) in [
        ("Box<int>", "hidden", "not public"),
        ("Box<int>", "missing", "not found"),
        ("Handle", "new", "not public"),
        ("Abstract", "new", "cannot construct an abstract class"),
        ("Abstract", "hidden", "not public"),
    ] {
        let error = select(name, &[(member, Some("chosen"))]).unwrap_err();
        assert!(
            error.contains(&format!("{name}::{member}")) && error.contains(reason),
            "{error}"
        );
    }
    let bare = inspect(
        &header,
        &[
            "Regular".into(),
            "Abstract".into(),
            "AbstractBox<int>".into(),
        ],
        &[],
    )
    .unwrap();
    assert!(matches!(&bare[0], Declaration::Class(class) if class.owned
        && class.constructors.len() == 1 && class.methods.len() == 1));
    for decl in &bare[1..] {
        assert!(matches!(decl, Declaration::Class(class) if !class.owned
            && class.constructors.is_empty() && class.methods.len() == 1
            && class.methods[0].name.ends_with("::read")));
    }
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn resolves_value_aliases_and_reuses_native_mirrors() {
    isolate_clang_test!(resolves_value_aliases_and_reuses_native_mirrors);
    let header = std::env::temp_dir().join(format!(
        "zeo-cpp-value-{}-{}.hpp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(
        &header,
        r"
        namespace demo {
            struct Context;
            enum class Mode : unsigned short { Large = 50000 };
            template<class T> struct Pair {
                T x, y;
                constexpr Pair(T x, T y) : x(x), y(y) {}
            };
            using Point = Pair<float>;
            struct Nested { Point point; Mode mode; Context* context; };
            inline Nested round_trip(const Nested& value) noexcept { return value; }
        }
        ",
    )
    .unwrap();
    let requests = [
        SelectionRequest::from("demo::round_trip"),
        SelectionRequest {
            alias: Some("Position".into()),
            value_struct: true,
            ..SelectionRequest::from("demo::Point")
        },
        SelectionRequest::from("demo::Mode::Large"),
    ];
    let declarations = match inspect(&header, &requests, &[]) {
        Ok(declarations) => declarations,
        Err(error) if error.contains("requires libclang") => return,
        Err(error) => panic!("{error}"),
    };
    let Declaration::Functions(functions) = &declarations[0] else {
        panic!("expected free function");
    };
    let ValueType::ValueStruct {
        definition,
        by_const_ref: true,
    } = &functions[0].parameters[0]
    else {
        panic!("expected a translated const-reference parameter");
    };
    assert!(
        matches!(&definition.fields[0].ty, ValueType::ValueStruct { definition, .. } if definition.zeo_name == "Position")
    );
    assert!(matches!(
        &definition.fields[1].ty,
        ValueType::Enum {
            underlying_signed: false,
            underlying_bits: 16,
            ..
        }
    ));
    assert!(matches!(
        &definition.fields[2].ty,
        ValueType::Pointer { is_ref: false, .. }
    ));
    assert!(
        matches!(&declarations[2], Declaration::Constant(constant) if constant.value == "50000")
    );
    let mut binding = test_binding("zcpp_value");
    binding.header = header;
    binding.cxx_name = requests[0].name.clone();
    binding.function = functions[0].clone();
    let rendered = adapter(&binding).unwrap();
    assert_eq!(rendered.matches("static To zcpp_bit_cast").count(), 1);
    assert_eq!(rendered.matches("struct zcpp_val_").count(), 2);
    assert_eq!(rendered.matches("static_assert(offsetof(").count(), 5);

    let repeated = [
        requests[1].clone(),
        SelectionRequest {
            alias: Some("OtherPosition".into()),
            value_struct: true,
            ..SelectionRequest::from("demo::Pair<float>")
        },
    ];
    assert!(
        inspect(&binding.header, &repeated, &[])
            .unwrap_err()
            .contains("duplicate C++ value type")
    );
    std::fs::remove_file(&binding.header).unwrap();
}
