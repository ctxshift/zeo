mod target;
#[cfg(test)]
mod tests;
mod validate;

pub(crate) use target::command_world_version;
pub use target::{ArtifactKind, Platform};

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
    pub law_targets: BTreeMap<String, LawTarget>,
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
    pub c: Option<C>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct C {
    #[serde(flatten)]
    base: CInputs,
    #[serde(default = "default_c_standard")]
    language_standard: String,
    windows_x64: Option<CInputs>,
    windows_arm64: Option<CInputs>,
    linux_x64: Option<CInputs>,
    linux_arm64: Option<CInputs>,
    macos_arm64: Option<CInputs>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct CInputs {
    #[serde(default)]
    include_dirs: Vec<PathBuf>,
    #[serde(default)]
    sources: Vec<PathBuf>,
    #[serde(default)]
    defines: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct COptions {
    pub include_dirs: Vec<PathBuf>,
    pub defines: BTreeMap<String, String>,
    pub standard: String,
}

impl COptions {
    pub(crate) fn native_defaults(target: Option<&str>) -> Option<Self> {
        // Linux native sources can use POSIX extensions such as dlsym function pointers.
        matches!(target, Some("linux-x64" | "linux-arm64")).then(|| Self {
            include_dirs: Vec::new(),
            defines: BTreeMap::from([("_DEFAULT_SOURCE".into(), "1".into())]),
            standard: "c11".into(),
        })
    }

    pub(crate) fn import_args(&self) -> Vec<String> {
        std::iter::once(format!("-std={}", self.standard))
            .chain(
                self.include_dirs
                    .iter()
                    .map(|dir| format!("-I{}", dir.display())),
            )
            .chain(
                self.defines
                    .iter()
                    .map(|(name, value)| format!("-D{name}={value}")),
            )
            .collect()
    }
}

impl C {
    fn host_overrides(&self) -> impl Iterator<Item = (&'static str, &CInputs)> {
        [
            ("windows-x64", self.windows_x64.as_ref()),
            ("windows-arm64", self.windows_arm64.as_ref()),
            ("linux-x64", self.linux_x64.as_ref()),
            ("linux-arm64", self.linux_arm64.as_ref()),
            ("macos-arm64", self.macos_arm64.as_ref()),
        ]
        .into_iter()
        .filter_map(|(host, inputs)| Some((host, inputs?)))
    }

    fn target(&self, target: Option<&str>) -> Option<&CInputs> {
        let target = target?;
        self.host_overrides()
            .find(|(name, _)| *name == target)
            .map(|(_, inputs)| inputs)
    }

    fn sources(&self, target: Option<&str>) -> impl Iterator<Item = &PathBuf> {
        self.base.sources.iter().chain(
            self.target(target)
                .into_iter()
                .flat_map(|target| &target.sources),
        )
    }

    fn options(&self, root: &Path, target: Option<&str>) -> COptions {
        let mut include_dirs = Vec::new();
        let mut defines = self.base.defines.clone();
        let target = self.target(target);
        for layer in std::iter::once(&self.base).chain(target) {
            for dir in &layer.include_dirs {
                let dir = root.join(dir);
                if !include_dirs.contains(&dir) {
                    include_dirs.push(dir);
                }
            }
        }
        if let Some(target) = target {
            defines.extend(target.defines.clone());
        }
        COptions {
            include_dirs,
            defines,
            standard: self.language_standard.clone(),
        }
    }
}

fn default_c_standard() -> String {
    "c11".into()
}

pub(super) fn native_host() -> Option<&'static str> {
    native_package_target((std::env::consts::ARCH, std::env::consts::OS))
}

pub(crate) fn native_package_target(target: (&str, &str)) -> Option<&'static str> {
    match target {
        ("x86_64", "windows") => Some("windows-x64"),
        ("aarch64", "windows") => Some("windows-arm64"),
        ("x86_64", "linux") => Some("linux-x64"),
        ("aarch64", "linux") => Some("linux-arm64"),
        ("aarch64", "macos") => Some("macos-arm64"),
        _ => None,
    }
}

pub(super) fn without_current_dir(path: &Path) -> PathBuf {
    path.components()
        .filter(|component| !matches!(component, std::path::Component::CurDir))
        .collect()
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
    pub native_dependencies: Option<Vec<String>>,
    pub world: Option<String>,
    #[serde(default)]
    pub wit_bindings: WitBindings,
    #[serde(default)]
    pub integration_test: bool,
    #[serde(default)]
    pub single_threaded: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct LawTarget {
    pub root_module: String,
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

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ProfileOverrides {
    optimization: Option<String>,
    debug_info: Option<bool>,
    cross_unit_inlining: Option<String>,
    lto: Option<String>,
    runtime_checks: Option<bool>,
    float_mode: Option<String>,
    linker: Option<String>,
    incremental_link: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum LtoMode {
    #[default]
    Off,
    Thin,
    Auto,
}

impl LtoMode {
    #[must_use]
    pub fn is_enabled(self) -> bool {
        self != Self::Off
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Thin => "thin",
            Self::Auto => "auto",
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "off" => Ok(Self::Off),
            "thin" => Ok(Self::Thin),
            "auto" => Ok(Self::Auto),
            _ => Err(format!(
                "unsupported lto '{text}'; expected off, thin, or auto"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum LinkerPreference {
    #[default]
    Auto,
    System,
    Lld,
    Mold,
}

impl LinkerPreference {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "auto" => Ok(Self::Auto),
            "system" => Ok(Self::System),
            "lld" => Ok(Self::Lld),
            "mold" => Ok(Self::Mold),
            _ => Err(format!(
                "unsupported linker '{text}'; expected auto, system, lld, or mold"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum FloatMode {
    #[default]
    Strict,
    Fast,
}

impl FloatMode {
    #[must_use]
    pub fn is_fast(self) -> bool {
        self == Self::Fast
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Fast => "fast",
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "strict" => Ok(Self::Strict),
            "fast" => Ok(Self::Fast),
            _ => Err(format!(
                "unsupported float-mode '{text}'; expected strict or fast"
            )),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CompileProfile<'a> {
    pub name: &'a str,
    pub optimized: bool,
    pub debug_info: bool,
    pub lto: LtoMode,
    pub runtime_checks: bool,
    pub float_mode: FloatMode,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub optimized: bool,
    pub debug_info: bool,
    pub lto: LtoMode,
    pub runtime_checks: bool,
    pub float_mode: FloatMode,
    pub linker: LinkerPreference,
    pub incremental_link: bool,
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
            lto: if name == "shipping" {
                LtoMode::Auto
            } else {
                LtoMode::Off
            },
            runtime_checks: true,
            float_mode: FloatMode::Strict,
            linker: LinkerPreference::Auto,
            incremental_link: false,
        })
    }

    #[must_use]
    pub fn compile_key(&self) -> CompileProfile<'_> {
        CompileProfile {
            name: &self.name,
            optimized: self.optimized,
            debug_info: self.debug_info,
            lto: self.lto,
            runtime_checks: self.runtime_checks,
            float_mode: self.float_mode,
        }
    }

    pub fn validate_overrides(&self) -> Result<(), String> {
        match (self.name.as_str(), self.lto) {
            ("debug", LtoMode::Thin | LtoMode::Auto) => {
                return Err("profile 'debug': lto must be 'off'".into());
            }
            ("iteration", LtoMode::Auto) => {
                return Err(
                    "profile 'iteration': lto must be 'off' or 'thin'; shipping also supports 'auto'"
                        .into(),
                );
            }
            _ => {}
        }
        if self.name == "shipping" && self.incremental_link {
            return Err("profile 'shipping' does not support incremental-link = true".into());
        }
        Ok(())
    }
}

impl Manifest {
    pub(crate) fn c_options(&self, root: &Path) -> Option<COptions> {
        self.c_options_for(root, native_host())
    }

    pub(super) fn c_options_for(&self, root: &Path, target: Option<&str>) -> Option<COptions> {
        self.c.as_ref().map(|c| c.options(root, target))
    }

    pub(super) fn native_c_sources(&self, target: Option<&str>) -> impl Iterator<Item = &PathBuf> {
        self.c.iter().flat_map(move |c| c.sources(target))
    }

    pub(crate) fn declares_host_c_sources(&self) -> bool {
        self.c.as_ref().is_some_and(|c| {
            !c.base.sources.is_empty()
                || c.host_overrides()
                    .any(|(_, inputs)| !inputs.sources.is_empty())
        })
    }

    pub fn target_c_sources(&self, platform: Platform) -> impl Iterator<Item = &PathBuf> {
        let selected = match platform {
            Platform::Host => &self.native_sources,
            Platform::Wasm32Wasip3
            | Platform::Wasm32Freestanding
            | Platform::Wasm64Freestanding => &self.wasi_sources,
        };
        self.common_sources.iter().chain(selected).chain(
            self.native_c_sources(native_host())
                .filter(move |_| platform == Platform::Host),
        )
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
            .validate(path.parent())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        manifest.fingerprint = crate::fingerprint::bytes(text.as_bytes());
        Ok(manifest)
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
                    "off" => LtoMode::Off,
                    "thin" if name == "iteration" || name == "shipping" => LtoMode::Thin,
                    "auto" if name == "shipping" => LtoMode::Auto,
                    _ => {
                        return Err(format!(
                            "profile '{name}': lto must be 'off'; iteration also supports 'thin' and shipping supports 'auto'"
                        ));
                    }
                };
            }
            if let Some(linker) = &options.linker {
                profile.linker = LinkerPreference::parse(linker)
                    .map_err(|error| format!("profile '{name}': {error}"))?;
            }
            if let Some(incremental) = options.incremental_link {
                profile.incremental_link = incremental;
            }
            if let Some(debug) = options.debug_info {
                profile.debug_info = debug;
            }
            if let Some(checks) = options.runtime_checks {
                profile.runtime_checks = checks;
            }
            if let Some(float_mode) = &options.float_mode {
                profile.float_mode = FloatMode::parse(float_mode)
                    .map_err(|error| format!("profile '{name}': {error}"))?;
            }
        }
        profile.validate_overrides()?;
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

    pub(crate) fn law_directories(&self, source_root: &Path) -> Vec<PathBuf> {
        self.law_targets
            .values()
            .map(|target| source_root.join(target.root_module.replace('.', "/")))
            .collect()
    }
}

pub(crate) fn manifest_parser_id() -> String {
    let mut bytes = Vec::with_capacity(
        include_bytes!("mod.rs").len()
            + include_bytes!("target.rs").len()
            + include_bytes!("validate.rs").len(),
    );
    bytes.extend_from_slice(include_bytes!("mod.rs"));
    bytes.extend_from_slice(include_bytes!("target.rs"));
    bytes.extend_from_slice(include_bytes!("validate.rs"));
    crate::fingerprint::bytes(&bytes)[..12].to_owned()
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

pub(crate) fn default_output(
    source: &Path,
    name: &str,
    kind: ArtifactKind,
    platform: Platform,
    native_os: &str,
) -> PathBuf {
    let safe_name = if !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        name.to_owned()
    } else {
        crate::project::symbol(name)
    };
    let filename = if platform.is_wasm() {
        format!("{safe_name}.wasm")
    } else {
        match kind {
            ArtifactKind::Executable if native_os == "windows" => format!("{safe_name}.exe"),
            ArtifactKind::Executable => safe_name,
            ArtifactKind::StaticLibrary if native_os == "windows" => format!("{safe_name}.lib"),
            ArtifactKind::StaticLibrary => format!("lib{safe_name}.a"),
            ArtifactKind::SharedLibrary if native_os == "windows" => format!("{safe_name}.dll"),
            ArtifactKind::SharedLibrary if native_os == "macos" => format!("lib{safe_name}.dylib"),
            ArtifactKind::SharedLibrary => format!("lib{safe_name}.so"),
            ArtifactKind::Component => format!("{safe_name}.wasm"),
        }
    };
    source
        .parent()
        .unwrap_or(Path::new("."))
        .join("build")
        .join(filename)
}
