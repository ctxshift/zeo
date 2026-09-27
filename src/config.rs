use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Manifest {
    #[serde(skip)]
    pub fingerprint: String,
    pub manifest_version: u32,
    pub package: Package,
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    #[serde(default)]
    pub targets: BTreeMap<String, Target>,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileOverrides>,
    #[serde(default)]
    pub build_steps: BTreeMap<String, crate::build_steps::Step>,
    #[serde(default)]
    pub common_sources: Vec<PathBuf>,
    #[serde(default)]
    pub native_sources: Vec<PathBuf>,
    #[serde(default)]
    pub wasi_sources: Vec<PathBuf>,
    #[serde(default)]
    pub native_assets: BTreeMap<String, NativeAssets>,
    pub cpp: Option<Cpp>,
    pub c: Option<CImportSettings>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct CImportSettings {
    #[serde(default)]
    pub include_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub defines: BTreeMap<String, String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Cpp {
    #[serde(default)]
    pub include_dirs: Vec<PathBuf>,
    #[serde(default)]
    pub sources: Vec<PathBuf>,
    #[serde(default)]
    pub defines: BTreeMap<String, String>,
    #[serde(default = "default_cpp_standard")]
    pub language_standard: String,
}

fn default_cpp_standard() -> String {
    "c++17".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct NativeAssets {
    pub link_inputs: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    pub path: Option<PathBuf>,
    pub registry: Option<String>,
    pub package: Option<String>,
    pub version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Package {
    pub name: String,
    pub version: String,
    pub source_root: PathBuf,
    pub minimum_compiler_version: Option<String>,
    pub namespace: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Target {
    pub kind: ArtifactKind,
    pub root_module: String,
    pub platform: Option<Platform>,
    pub world: Option<String>,
    #[serde(default)]
    pub wit_bindings: WitBindings,
    #[serde(default)]
    pub integration_test: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum WitBindings {
    #[default]
    Zeo,
    Native,
}

impl Target {
    pub fn effective_platform(&self) -> Platform {
        self.platform
            .unwrap_or(if self.kind == ArtifactKind::Component {
                Platform::Wasm32Wasip3
            } else {
                Platform::Host
            })
    }

    pub fn is_integration_test(&self, name: &str) -> bool {
        self.integration_test || name.starts_with("test_")
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    #[default]
    Host,
    Wasm32Wasip3,
}

impl Platform {
    pub fn requires_package_c_backend(self) -> bool {
        matches!(self, Self::Wasm32Wasip3)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "host" => Ok(Self::Host),
            "wasm32-wasip3" => Ok(Self::Wasm32Wasip3),
            _ => Err(format!(
                "unsupported platform '{text}'; expected host or wasm32-wasip3"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactKind {
    #[default]
    Executable,
    StaticLibrary,
    SharedLibrary,
    Component,
}

impl ArtifactKind {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "executable" => Ok(Self::Executable),
            "static-library" => Ok(Self::StaticLibrary),
            "shared-library" => Ok(Self::SharedLibrary),
            "component" => Ok(Self::Component),
            _ => Err(format!(
                "unsupported target kind '{text}'; expected executable, static-library, shared-library, or component"
            )),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Executable => {
                if cfg!(windows) {
                    "exe"
                } else {
                    "bin"
                }
            }
            Self::StaticLibrary => {
                if cfg!(windows) {
                    "lib"
                } else {
                    "a"
                }
            }
            Self::SharedLibrary => {
                if cfg!(windows) {
                    "dll"
                } else {
                    "so"
                }
            }
            Self::Component => "wasm",
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ProfileOverrides {
    optimization: Option<String>,
    debug_info: Option<bool>,
    cross_unit_inlining: Option<String>,
    lto: Option<String>,
    runtime_checks: Option<bool>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub optimized: bool,
    pub debug_info: bool,
    pub lto: bool,
    pub runtime_checks: bool,
}

impl Profile {
    pub fn named(name: &str) -> Result<Self, String> {
        if !matches!(name, "debug" | "iteration" | "shipping") {
            return Err(format!(
                "unknown profile '{name}'; expected debug, iteration or shipping"
            ));
        }
        Ok(Self {
            name: name.into(),
            optimized: name != "debug",
            debug_info: name != "shipping",
            lto: name == "shipping",
            runtime_checks: true,
        })
    }
}

impl Manifest {
    pub fn target_c_sources(&self, platform: Platform) -> impl Iterator<Item = &PathBuf> {
        let selected = match platform {
            Platform::Host => &self.native_sources,
            Platform::Wasm32Wasip3 => &self.wasi_sources,
        };
        self.common_sources.iter().chain(selected)
    }

    pub fn has_c_backend(&self, platform: Platform) -> bool {
        self.target_c_sources(platform).next().is_some()
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut manifest: Self = toml::from_str(&text).map_err(|e| {
            let mut report = crate::syntax::Diagnostic::new(
                e.span().map_or(0, |s| s.start),
                e.message(),
            )
            .render(path, &text);
            if e.message().contains("unknown field") {
                report.push_str("\nCheck the field spelling. If this manifest uses a newer Zeo feature, this compiler binary may be stale even when its version matches. Run `zeo --build-info` to identify it, then rebuild or reinstall Zeo and the VS Code extension.");
            }
            report
        })?;
        manifest
            .validate()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        manifest.fingerprint = crate::fingerprint::bytes(text.as_bytes());
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), String> {
        if self.manifest_version != 1 {
            return Err("unsupported manifest-version; expected 1".into());
        }
        if self.package.name.is_empty() || self.package.version.is_empty() {
            return Err("package name and version must be nonempty".into());
        }
        if let Some(required) = &self.package.minimum_compiler_version {
            let minimum = version_numbers(required)
                .ok_or("minimum-compiler-version must be an exact major.minor.patch version")?;
            let actual = version_numbers(env!("CARGO_PKG_VERSION")).unwrap();
            if actual < minimum {
                return Err(format!(
                    "package '{}' requires Zeo compiler {required} or newer (current {}); run `zeo --build-info` to identify this binary, then update Zeo",
                    self.package.name,
                    env!("CARGO_PKG_VERSION")
                ));
            }
        }
        relative_path(&self.package.source_root)?;
        if let Some(c) = &self.c {
            for directory in &c.include_dirs {
                relative_path(directory)
                    .map_err(|_| "c.include-dirs must be relative package paths")?;
            }
            for (name, value) in &c.defines {
                if name.is_empty()
                    || !name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
                    || !name
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
                    || value.contains(['\n', '\r', '\0'])
                {
                    return Err("c.defines requires C identifiers and single-line values".into());
                }
            }
        }
        if let Some(cpp) = &self.cpp {
            if !matches!(cpp.language_standard.as_str(), "c++17" | "c++20" | "c++23") {
                return Err("cpp.language-standard must be c++17, c++20, or c++23".into());
            }
            for (name, value) in &cpp.defines {
                if name.is_empty()
                    || !name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
                    || !name
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
                    || value.contains(['\n', '\r', '\0'])
                {
                    return Err(
                        "cpp.defines requires C++ identifiers and single-line values".into(),
                    );
                }
            }
            for directory in &cpp.include_dirs {
                relative_path(directory)
                    .map_err(|_| "cpp.include-dirs must be relative package paths")?;
            }
            let mut seen = std::collections::BTreeSet::new();
            for source in &cpp.sources {
                relative_path(source).map_err(|_| "cpp.sources must be relative package paths")?;
                if !seen.insert(source) {
                    return Err("duplicate cpp.sources entry".into());
                }
                if !source.starts_with(&self.package.source_root)
                    || !matches!(
                        source.extension().and_then(|extension| extension.to_str()),
                        Some("cpp" | "cc" | "cxx")
                    )
                {
                    return Err(
                        "cpp.sources must be .cpp, .cc, or .cxx files under source-root".into(),
                    );
                }
            }
        }
        if let Some(namespace) = &self.package.namespace
            && (namespace.is_empty()
                || namespace.contains('.')
                || module_path(namespace).is_err()
                || self.dependencies.contains_key(namespace))
        {
            return Err(format!(
                "invalid or conflicting package namespace '{namespace}'"
            ));
        }
        for (label, sources) in [
            ("common-sources", &self.common_sources),
            ("native-sources", &self.native_sources),
            ("wasi-sources", &self.wasi_sources),
        ] {
            let mut seen = std::collections::BTreeSet::new();
            for source in sources {
                relative_path(source)
                    .map_err(|_| format!("{label} must be relative package paths"))?;
                if source.extension().is_none_or(|extension| extension != "c") {
                    return Err(format!("{label} must use .c filenames"));
                }
                if !source.starts_with(&self.package.source_root) {
                    return Err(format!("{label} must be within source-root"));
                }
                if !seen.insert(source) {
                    return Err(format!("duplicate {label} entry"));
                }
            }
        }
        for (label, sources) in [
            ("native-sources", &self.native_sources),
            ("wasi-sources", &self.wasi_sources),
        ] {
            if let Some(source) = sources
                .iter()
                .find(|source| self.common_sources.contains(source))
            {
                return Err(format!(
                    "{} appears in both common-sources and {label}",
                    source.display()
                ));
            }
        }
        for (host, assets) in &self.native_assets {
            let extensions = match host.as_str() {
                "windows-x64" => ["obj", "lib"],
                "linux-x64" => ["o", "a"],
                _ => return Err(format!("unsupported native asset host '{host}'")),
            };
            if assets.link_inputs.is_empty() {
                return Err(format!("native asset host '{host}' needs link inputs"));
            }
            let mut names = std::collections::BTreeSet::new();
            for input in &assets.link_inputs {
                relative_path(input).map_err(|_| "native assets must be relative package paths")?;
                if !input.starts_with(&self.package.source_root) {
                    return Err("native assets must be within source-root".into());
                }
                if input
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_none_or(|extension| !extensions.contains(&extension))
                {
                    return Err(format!(
                        "native asset for '{host}' has an unsupported extension"
                    ));
                }
                if !names.insert(input) {
                    return Err("duplicate native asset".into());
                }
            }
        }
        for (alias, dependency) in &self.dependencies {
            if alias.contains('.') || module_path(alias).is_err() || alias.is_empty() {
                return Err(format!("invalid dependency alias '{alias}'"));
            }
            match (
                &dependency.path,
                &dependency.registry,
                &dependency.package,
                &dependency.version,
            ) {
                (Some(path), None, None, None) if !path.as_os_str().is_empty() => {}
                (None, Some(registry), Some(package), Some(version)) => {
                    for part in [registry, package] {
                        if part.is_empty()
                            || !part
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                        {
                            return Err(format!("invalid published source component '{part}'"));
                        }
                    }
                    if version_numbers(version).is_none() {
                        return Err(
                            "published versions must be exact major.minor.patch versions".into(),
                        );
                    }
                }
                _ => {
                    return Err(format!(
                        "dependency '{alias}' must select either path or registry/package/version"
                    ));
                }
            }
        }
        for (name, target) in &self.targets {
            module_path(&target.root_module)?;
            match (
                target.kind,
                target.effective_platform(),
                target.world.as_deref(),
            ) {
                (ArtifactKind::Component, Platform::Wasm32Wasip3, Some(world)) => {
                    validate_component_world(world)
                        .map_err(|error| format!("component target '{name}': {error}"))?;
                }
                (ArtifactKind::Component, Platform::Host, _) => {
                    return Err(format!(
                        "component target '{name}' requires platform = 'wasm32-wasip3'"
                    ));
                }
                (ArtifactKind::Component, _, None) => {
                    return Err(format!("component target '{name}' requires a WIT world"));
                }
                (_, Platform::Wasm32Wasip3, _) => {
                    return Err(format!(
                        "target '{name}' must use kind = 'component' for wasm32-wasip3"
                    ));
                }
                (_, Platform::Host, Some(_)) => {
                    return Err(format!("host target '{name}' cannot select a WIT world"));
                }
                (_, Platform::Host, None) => {}
            }
            if target.wit_bindings == WitBindings::Native && target.kind != ArtifactKind::Component
            {
                return Err(format!(
                    "target '{name}' uses native WIT bindings without a component world"
                ));
            }
            if target.wit_bindings == WitBindings::Native
                && target
                    .world
                    .as_deref()
                    .and_then(command_world_version)
                    .is_some()
            {
                return Err(format!(
                    "target '{name}' uses native WIT bindings for the built-in command world"
                ));
            }
            if target.is_integration_test(name) {
                if !matches!(
                    target.kind,
                    ArtifactKind::Executable | ArtifactKind::Component
                ) {
                    return Err(format!(
                        "integration test target '{name}' must be executable or a WASI component"
                    ));
                }
                if let Some((implementation, _)) =
                    self.targets.iter().find(|(other_name, other)| {
                        !other.is_integration_test(other_name)
                            && other.root_module == target.root_module
                    })
                {
                    return Err(format!(
                        "integration test target '{name}' and implementation target '{implementation}' share root-module '{}'; move integration tests to a distinct module and import the public API",
                        target.root_module
                    ));
                }
            }
        }
        crate::build_steps::validate(self)?;
        for name in self.profiles.keys() {
            self.profile(name)?;
        }
        Ok(())
    }

    pub fn profile(&self, name: &str) -> Result<Profile, String> {
        let mut profile = Profile::named(name)?;
        if let Some(options) = self.profiles.get(name) {
            let expected = match name {
                "debug" => "none",
                "iteration" => "speed",
                _ => "maximum",
            };
            if options
                .optimization
                .as_deref()
                .is_some_and(|o| o != expected)
            {
                return Err(format!(
                    "profile '{name}' requires optimization = '{expected}'"
                ));
            }
            let boundary = if name == "shipping" {
                "allowed"
            } else {
                "explicit"
            };
            if options
                .cross_unit_inlining
                .as_deref()
                .is_some_and(|o| o != boundary)
            {
                return Err(format!(
                    "profile '{name}' requires cross-unit-inlining = '{boundary}'"
                ));
            }
            if let Some(lto) = &options.lto {
                profile.lto = match lto.as_str() {
                    "off" => false,
                    "auto" if name == "shipping" => true,
                    _ => {
                        return Err(format!(
                            "profile '{name}': lto must be 'off'; shipping also supports 'auto'"
                        ));
                    }
                };
            }
            if let Some(debug) = options.debug_info {
                profile.debug_info = debug;
            }
            if let Some(checks) = options.runtime_checks {
                profile.runtime_checks = checks;
            }
        }
        Ok(profile)
    }

    pub fn target(&self, name: Option<&str>) -> Result<&Target, String> {
        if let Some(name) = name {
            self.targets
                .get(name)
                .ok_or_else(|| format!("unknown target '{name}'"))
        } else if self.targets.len() == 1 {
            Ok(self.targets.values().next().unwrap())
        } else {
            Err("select a manifest target with --target NAME".into())
        }
    }
}

pub(crate) fn command_world_version(world: &str) -> Option<&str> {
    match world {
        "wasi:cli/command@0.3.0" => Some("0.3.0"),
        "wasi:cli/command@0.3.1" => Some("0.3.1"),
        _ => None,
    }
}

fn validate_component_world(world: &str) -> Result<(), String> {
    let (path, version) = world
        .rsplit_once('@')
        .ok_or("WIT world must pin an exact version, such as wasi:cli/command@0.3.0")?;
    if version_numbers(version).is_none() {
        return Err("WIT world version must be exact major.minor.patch".into());
    }
    let Some((namespace, package_world)) = path.split_once(':') else {
        return Err("WIT world must name namespace:package/world@version".into());
    };
    let Some((package, name)) = package_world.split_once('/') else {
        return Err("WIT world must name namespace:package/world@version".into());
    };
    if [namespace, package, name].iter().any(|part| {
        part.is_empty()
            || !part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    }) {
        return Err("WIT world must name namespace:package/world@version".into());
    }
    if namespace == "wasi" && !matches!(version, "0.3.0" | "0.3.1") {
        return Err("this Zeo target supports WASI 0.3.0 and 0.3.1 only".into());
    }
    Ok(())
}

pub(crate) fn manifest_parser_id() -> String {
    crate::fingerprint::bytes(include_bytes!("config.rs"))[..12].to_owned()
}

pub(crate) fn version_numbers(version: &str) -> Option<[u64; 3]> {
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|part| {
            part.is_empty()
                || !part.bytes().all(|b| b.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
        })
    {
        return None;
    }
    Some([
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ])
}

pub fn module_path(module: &str) -> Result<PathBuf, String> {
    if module.is_empty() {
        return Ok(PathBuf::new());
    }
    if module.split('.').any(|part| {
        part.is_empty()
            || !part
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
    }) {
        return Err(format!(
            "invalid root-module '{module}'; expected dotted identifiers"
        ));
    }
    Ok(PathBuf::from(module.replace('.', "/")))
}

fn relative_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty()
        || path.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err("source-root must be a relative path within the package".into());
    }
    Ok(())
}

#[cfg(test)]
mod compatibility_tests {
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
}
