use super::*;

#[test]
fn validates_macos_arm64_native_asset_paths() {
    for (host, asset, expected_error) in [
        ("macos-arm64", "src/native/libuv.a", None),
        ("macos-arm64", "src/native/shim.o", None),
        (
            "macos-arm64",
            "src/native/libuv.dylib",
            Some("unsupported extension"),
        ),
        (
            "macos-arm64",
            "src/native/shim.obj",
            Some("unsupported extension"),
        ),
        ("macos-arm64", "native/libuv.a", Some("within source-root")),
        (
            "macos-x64",
            "src/native/libuv.a",
            Some("unsupported native asset host"),
        ),
    ] {
        let manifest: Manifest = toml::from_str(&format!(
            "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[native-assets.{host}]\nlink-inputs = ['{asset}']\n"
        ))
        .unwrap();
        let result = manifest.validate(None);
        if let Some(expected_error) = expected_error {
            assert!(result.unwrap_err().contains(expected_error));
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn validates_linux_arm64_native_asset_paths() {
    for (host, asset, expected_error) in [
        ("linux-arm64", "src/native/libuv.a", None),
        ("linux-arm64", "src/native/shim.o", None),
        (
            "linux-arm64",
            "src/native/libuv.so",
            Some("unsupported extension"),
        ),
        (
            "linux-arm64",
            "src/native/shim.obj",
            Some("unsupported extension"),
        ),
        ("linux-arm64", "native/libuv.a", Some("within source-root")),
    ] {
        let manifest: Manifest = toml::from_str(&format!(
            "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[native-assets.{host}]\nlink-inputs = ['{asset}']\n"
        ))
        .unwrap();
        let result = manifest.validate(None);
        if let Some(expected_error) = expected_error {
            assert!(result.unwrap_err().contains(expected_error));
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn validates_and_merges_host_c_inputs() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    let c = r"
[c]
include-dirs = ['include/base']
sources = ['src/base.c']
defines = { BASE = '1', HOST = '0' }

[c.windows-x64]
include-dirs = ['include/base', 'include/windows']
sources = ['src/windows.c']
defines = { HOST = '1', EMPTY = '' }

[c.windows-arm64]
include-dirs = ['include/base', 'include/windows-arm64']
sources = ['src/windows-arm64.c']
defines = { HOST = '5', EMPTY = '' }

[c.linux-x64]
include-dirs = ['include/base', 'include/linux']
sources = ['src/linux.c']
defines = { HOST = '2', EMPTY = '' }

[c.linux-arm64]
include-dirs = ['include/base', 'include/linux-arm64']
sources = ['src/linux-arm64.c']
defines = { HOST = '3', EMPTY = '' }

[c.macos-arm64]
include-dirs = ['include/base', 'include/macos-arm64']
sources = ['src/macos-arm64.c']
defines = { HOST = '4', EMPTY = '' }
";
    let manifest: Manifest = toml::from_str(&format!("{base}{c}")).unwrap();
    manifest.validate(None).unwrap();
    let options = manifest.c_options(Path::new("package")).unwrap();
    assert_eq!(options.standard, "c11");
    assert_eq!(options.defines["BASE"], "1");
    let host = match native_host() {
        Some("windows-x64") => Some(("windows", "1")),
        Some("windows-arm64") => Some(("windows-arm64", "5")),
        Some("linux-x64") => Some(("linux", "2")),
        Some("linux-arm64") => Some(("linux-arm64", "3")),
        Some("macos-arm64") => Some(("macos-arm64", "4")),
        _ => None,
    };
    let mut includes = vec![PathBuf::from("package/include/base")];
    let mut sources = vec![PathBuf::from("src/base.c")];
    if let Some((host, value)) = host {
        includes.push(PathBuf::from(format!("package/include/{host}")));
        sources.push(PathBuf::from(format!("src/{host}.c")));
        assert_eq!(options.defines["HOST"], value);
        assert_eq!(options.defines["EMPTY"], "");
    }
    assert_eq!(options.include_dirs, includes);
    assert!(manifest.target_c_sources(Platform::Host).eq(&sources));
    assert!(!manifest.has_c_backend(Platform::Wasm32Wasip3));

    for standard in ["c99", "c11", "c17"] {
        let manifest: Manifest =
            toml::from_str(&format!("{base}[c]\nlanguage-standard = '{standard}'")).unwrap();
        manifest.validate(None).unwrap();
    }
    let unknown = toml::from_str::<Manifest>(&format!("{base}[c.macos-x64]\nsources = []"));
    assert!(unknown.err().unwrap().message().contains("macos-x64"));

    for (top, settings, expected) in [
        (
            "",
            "[c]\nlanguage-standard = 'gnu11'",
            "c.language-standard",
        ),
        ("", "[c]\nsources = ['outside.c']", "c.sources"),
        ("", "[c]\nsources = ['src/no.cpp']", "c.sources"),
        (
            "",
            "[c]\nsources = ['src/a.c', 'src/a.c']",
            "duplicate source",
        ),
        (
            "",
            "[c]\nsources = ['src/a.c', './src/a.c']",
            "duplicate source",
        ),
        (
            "common-sources = ['src/a.c']\n",
            "[c]\nsources = ['src/a.c']",
            "duplicate source",
        ),
        (
            "native-sources = ['src/a.c']\n",
            "[c.linux-x64]\nsources = ['src/a.c']",
            "duplicate source",
        ),
        (
            "",
            "[c]\nsources = ['src/a.c']\n[c.windows-x64]\nsources = ['src/a.c']",
            "duplicate source",
        ),
        (
            "",
            "[c.windows-x64]\nsources = ['src/a.c', 'src/a.c']",
            "duplicate source",
        ),
        (
            "",
            "[c.windows-x64]\ninclude-dirs = ['../include']",
            "c.windows-x64.include-dirs",
        ),
        (
            "",
            "[c.linux-x64]\nsources = ['src/../outside.c']",
            "c.linux-x64.sources",
        ),
        ("", "[c]\ndefines = { 'BAD-NAME' = '1' }", "c.defines"),
        (
            "",
            "[c.linux-x64]\ndefines = { VALID = \"a\\nb\" }",
            "c.linux-x64.defines",
        ),
    ] {
        let invalid: Manifest = toml::from_str(&format!("{top}{base}{settings}")).unwrap();
        let error = invalid.validate(None).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }

    for host in ["linux-arm64", "macos-arm64"] {
        for (settings, diagnostic) in [
            ("sources = ['src/../outside.c']", "sources"),
            ("sources = ['src/base.c']", "sources"),
            ("include-dirs = ['../include']", "include-dirs"),
            ("defines = { 'BAD-NAME' = '1' }", "defines"),
        ] {
            let invalid: Manifest = toml::from_str(&format!(
                "{base}[c]\nsources = ['src/base.c']\n[c.{host}]\n{settings}"
            ))
            .unwrap();
            let error = invalid.validate(None).unwrap_err();
            assert!(error.contains(&format!("c.{host}.{diagnostic}")), "{error}");
        }
    }
}

#[test]
fn accepts_distinct_kelvin_sign_and_ascii_c_filenames() {
    let manifest: Manifest = toml::from_str(concat!(
        "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n",
        "[c]\nsources = ['src/\u{212A}.c', 'src/k.c']\n",
        "[c.windows-x64]\nsources = ['src/host.c']\n",
        "[c.linux-x64]\nsources = ['src/host.c']\n",
    ))
    .unwrap();
    manifest.validate(None).unwrap();
}

#[test]
fn rejects_c_source_path_aliases() {
    let package = "\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    for (legacy, c) in [
        ("", "[c]\nsources = ['src/a.c', 'src/./a.c']"),
        ("", "[c]\nsources = ['src\\a.c', 'src/a.c']"),
        (
            "",
            "[c]\nsources = ['src/a.c']\n[c.windows-x64]\nsources = ['src/A.c']",
        ),
        ("", "[c.windows-x64]\nsources = ['src/a.c', 'src/A.c']"),
        (
            "common-sources = ['src/A.c']",
            "[c.windows-x64]\nsources = ['src/a.c']",
        ),
        (
            "native-sources = ['src/A.c']",
            "[c.windows-x64]\nsources = ['src/a.c']",
        ),
        (r"native-sources = ['src/a.c', 'src\a.c']", ""),
        (
            "common-sources = ['src/a.c']\nnative-sources = ['src\\a.c']",
            "",
        ),
        ("wasi-sources = ['src/a.c', 'src/./a.c']", ""),
        ("", "[cpp]\nsources = ['src/a.cpp', 'src/./a.cpp']"),
    ] {
        let manifest: Manifest =
            toml::from_str(&format!("manifest-version = 1\n{legacy}{package}{c}")).unwrap();
        let error = manifest.validate(None).unwrap_err();
        assert!(error.contains("duplicate source"), "{error}");
    }

    let base_case_pair: Manifest = toml::from_str(&format!(
        "manifest-version = 1\n{package}[c]\nsources = ['src/a.c', 'src/A.c']"
    ))
    .unwrap();
    if cfg!(windows) {
        assert!(
            base_case_pair
                .validate(None)
                .unwrap_err()
                .contains("duplicate source")
        );
    } else {
        base_case_pair.validate(None).unwrap();
    }
}

#[test]
fn validates_cpp_import_settings() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    let valid: Manifest = toml::from_str(&format!(
        "{base}[cpp]\ninclude-dirs = ['src/native']\nlanguage-standard = 'c++20'\n"
    ))
    .unwrap();
    valid.validate(None).unwrap();
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\ninclude-dirs = ['../external']\n")).unwrap();
    assert!(
        invalid
            .validate(None)
            .unwrap_err()
            .contains("cpp.include-dirs")
    );
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\nlanguage-standard = 'c++11'\n")).unwrap();
    assert!(
        invalid
            .validate(None)
            .unwrap_err()
            .contains("cpp.language-standard")
    );
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\nsources = ['../outside.cpp']\n")).unwrap();
    assert!(invalid.validate(None).unwrap_err().contains("cpp.sources"));
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\ndefines = {{ 'BAD-NAME' = '1' }}\n")).unwrap();
    assert!(invalid.validate(None).unwrap_err().contains("cpp.defines"));
}

#[test]
fn validates_shared_c_sources_without_target_duplicates() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    let manifest: Manifest = toml::from_str(&format!(
        "common-sources = ['src/native/shared.c']\nnative-sources = ['src/native/host.c']\nwasi-sources = ['src/native/guest.c']\n{base}"
    ))
    .unwrap();
    manifest.validate(None).unwrap();
    for field in ["native-sources", "wasi-sources"] {
        let invalid: Manifest = toml::from_str(&format!(
            "common-sources = ['src/native/shared.c']\n{field} = ['src/native/shared.c']\n{base}"
        ))
        .unwrap();
        let error = invalid.validate(None).unwrap_err();
        assert!(error.contains("appears in both"), "{error}");
    }
}

#[test]
fn component_targets_pin_world_and_wasm_capabilities() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\n";
    let manifest: Manifest =
        toml::from_str(&format!("{base}world = 'wasi:cli/command@0.3.0'\n")).unwrap();
    manifest.validate(None).unwrap();
    let target = manifest.target(Some("app")).unwrap();
    assert_eq!(target.effective_platform(), Platform::Wasm32Wasip3);
    assert_eq!(target.kind.extension(), "wasm");
    let mut settings = crate::comptime::config::Settings::default();
    settings.select_target(target, false, false).unwrap();
    assert_eq!(settings.pointer_bits, 32);
    assert!(!settings.atomic32);
    assert_eq!(settings.world.as_deref(), Some("wasi:cli/command@0.3.0"));
    assert!(settings.select_target(target, true, false).is_ok());
    let mut wrong_pointer = crate::comptime::config::Settings::default();
    assert!(wrong_pointer.select_target(target, true, false).is_err());
    let mut wrong_atomics = crate::comptime::config::Settings::default();
    assert!(wrong_atomics.select_target(target, false, true).is_err());
    for (additional, expected) in [
        ("", "requires a WIT world"),
        (
            "world = 'wasi:cli/command@0.3'\n",
            "exact major.minor.patch",
        ),
        ("world = 'wasi:cli/command@0.2.0'\n", "WASI 0.3.0 and 0.3.1"),
        (
            "platform = 'host'\nworld = 'wasi:cli/command@0.3.1'\n",
            "requires platform",
        ),
    ] {
        let invalid: Manifest = toml::from_str(&format!("{base}{additional}")).unwrap();
        let error = invalid.validate(None).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let host: Manifest = toml::from_str(&base.replace("component", "executable")).unwrap();
    host.validate(None).unwrap();
    assert_eq!(
        host.target(Some("app")).unwrap().effective_platform(),
        Platform::Host
    );
}

#[test]
fn checks_exact_minimum_compiler_versions() {
    assert!(version_numbers("0.2.0") < version_numbers("0.10.0"));
    assert_eq!(version_numbers("01.2.0"), None);
    assert_eq!(version_numbers("1.2.3-beta"), None);
    let directory =
        std::env::temp_dir().join(format!("zeo-compiler-version-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let cleanup = crate::Scratch(directory.clone());
    let path = directory.join("package.toml");
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    std::fs::write(
        &path,
        format!(
            "{base}minimum-compiler-version = '{}'\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .unwrap();
    assert!(Manifest::load(&path).is_ok());
    std::fs::write(
        &path,
        format!("{base}minimum-compiler-version = '999.0.0'\n"),
    )
    .unwrap();
    assert!(
        Manifest::load(&path)
            .err()
            .unwrap()
            .contains("requires Zeo compiler 999.0.0")
    );
    assert!(
        Manifest::load(&path)
            .err()
            .unwrap()
            .contains("--build-info")
    );
    std::fs::write(
        &path,
        format!("{base}minimum-compiler-version = 'latest'\n"),
    )
    .unwrap();
    assert!(
        Manifest::load(&path)
            .err()
            .unwrap()
            .contains("exact major.minor.patch")
    );
    std::fs::write(&path, format!("{base}future-field = true\n")).unwrap();
    let error = Manifest::load(&path).err().unwrap();
    assert!(error.contains("unknown field `future-field`"), "{error}");
    assert!(
        error.contains("may be stale even when its version matches"),
        "{error}"
    );
    drop(cleanup);
}

#[test]
fn freestanding_wasm_targets_configure_pointer_bits_and_reject_wit_worlds() {
    assert_eq!(
        Platform::parse("wasm32-freestanding").unwrap(),
        Platform::Wasm32Freestanding
    );
    assert_eq!(
        Platform::parse("wasm64-freestanding").unwrap(),
        Platform::Wasm64Freestanding
    );
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.core]\nroot-module = 'core'\n";
    let wasm32: Manifest = toml::from_str(&format!(
        "{base}kind = 'shared-library'\nplatform = 'wasm32-freestanding'\n"
    ))
    .unwrap();
    wasm32.validate(None).unwrap();
    let target32 = wasm32.target(Some("core")).unwrap();
    assert_eq!(target32.effective_platform(), Platform::Wasm32Freestanding);
    let mut settings32 = crate::comptime::config::Settings::default();
    settings32.select_target(target32, false, false).unwrap();
    assert_eq!(settings32.pointer_bits, 32);
    assert!(!settings32.atomic32);
    assert!(settings32.select_target(target32, true, false).is_ok());

    let wasm64: Manifest = toml::from_str(&format!(
        "{base}kind = 'executable'\nplatform = 'wasm64-freestanding'\n"
    ))
    .unwrap();
    wasm64.validate(None).unwrap();
    let target64 = wasm64.target(Some("core")).unwrap();
    assert_eq!(target64.effective_platform(), Platform::Wasm64Freestanding);
    let mut settings64 = crate::comptime::config::Settings::default();
    settings64.select_target(target64, false, false).unwrap();
    assert_eq!(settings64.pointer_bits, 64);
    assert!(!settings64.atomic32);

    assert_eq!(
        default_output(
            Path::new("package.toml"),
            "core",
            ArtifactKind::SharedLibrary,
            Platform::Wasm32Freestanding,
            std::env::consts::OS,
        ),
        PathBuf::from("build/core.wasm")
    );

    for (extra, expected) in [
        (
            "kind = 'shared-library'\nplatform = 'wasm32-freestanding'\nworld = 'wasi:cli/command@0.3.0'\n",
            "cannot select a WIT world",
        ),
        (
            "kind = 'static-library'\nplatform = 'wasm32-freestanding'\n",
            "must use kind = 'executable' or 'shared-library'",
        ),
        (
            "kind = 'component'\nplatform = 'wasm32-freestanding'\n",
            "requires platform = 'wasm32-wasip3'",
        ),
    ] {
        let invalid: Manifest = toml::from_str(&format!("{base}{extra}")).unwrap();
        let error = invalid.validate(None).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn parses_and_validates_fast_link_and_thin_lto_profile_options() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    let valid: Manifest = toml::from_str(&format!(
        "{base}[profiles.iteration]\nlto = 'thin'\nlinker = 'lld'\nincremental-link = true\nfloat-mode = 'fast'\n"
    ))
    .unwrap();
    let profile = valid.profile("iteration").unwrap();
    assert_eq!(profile.lto, LtoMode::Thin);
    assert_eq!(profile.linker, LinkerPreference::Lld);
    assert!(profile.incremental_link);
    assert_eq!(profile.float_mode, FloatMode::Fast);

    for (toml_extra, expected) in [
        ("[profiles.debug]\nlto = 'thin'\n", "lto must be 'off'"),
        (
            "[profiles.shipping]\nincremental-link = true\n",
            "does not support incremental-link",
        ),
        (
            "[profiles.iteration]\nlinker = 'gold'\n",
            "unsupported linker",
        ),
        (
            "[profiles.iteration]\nfloat-mode = 'relaxed'\n",
            "unsupported float-mode",
        ),
    ] {
        let manifest: Manifest = toml::from_str(&format!("{base}{toml_extra}")).unwrap();
        let err = manifest
            .profile(if toml_extra.contains("debug") {
                "debug"
            } else if toml_extra.contains("shipping") {
                "shipping"
            } else {
                "iteration"
            })
            .unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
}
