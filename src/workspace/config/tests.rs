use super::*;

#[test]
fn validates_cpp_import_settings() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    let valid: Manifest = toml::from_str(&format!(
        "{base}[cpp]\ninclude-dirs = ['src/native']\nlanguage-standard = 'c++20'\n"
    ))
    .unwrap();
    valid.validate().unwrap();
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\ninclude-dirs = ['../external']\n")).unwrap();
    assert!(invalid.validate().unwrap_err().contains("cpp.include-dirs"));
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\nlanguage-standard = 'c++11'\n")).unwrap();
    assert!(
        invalid
            .validate()
            .unwrap_err()
            .contains("cpp.language-standard")
    );
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\nsources = ['../outside.cpp']\n")).unwrap();
    assert!(invalid.validate().unwrap_err().contains("cpp.sources"));
    let invalid: Manifest =
        toml::from_str(&format!("{base}[cpp]\ndefines = {{ 'BAD-NAME' = '1' }}\n")).unwrap();
    assert!(invalid.validate().unwrap_err().contains("cpp.defines"));
}

#[test]
fn validates_shared_c_sources_without_target_duplicates() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n";
    let manifest: Manifest = toml::from_str(&format!(
        "common-sources = ['src/native/shared.c']\nnative-sources = ['src/native/host.c']\nwasi-sources = ['src/native/guest.c']\n{base}"
    ))
    .unwrap();
    manifest.validate().unwrap();
    for field in ["native-sources", "wasi-sources"] {
        let invalid: Manifest = toml::from_str(&format!(
            "common-sources = ['src/native/shared.c']\n{field} = ['src/native/shared.c']\n{base}"
        ))
        .unwrap();
        let error = invalid.validate().unwrap_err();
        assert!(error.contains("appears in both"), "{error}");
    }
}

#[test]
fn component_targets_pin_world_and_wasm_capabilities() {
    let base = "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\n";
    let manifest: Manifest =
        toml::from_str(&format!("{base}world = 'wasi:cli/command@0.3.0'\n")).unwrap();
    manifest.validate().unwrap();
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
        let error = invalid.validate().unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let host: Manifest = toml::from_str(&base.replace("component", "executable")).unwrap();
    host.validate().unwrap();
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
    wasm32.validate().unwrap();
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
    wasm64.validate().unwrap();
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
        let error = invalid.validate().unwrap_err();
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
