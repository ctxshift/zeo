#[cfg(test)]
mod tests;
mod validate;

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
    linux_x64: Option<CInputs>,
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
    fn host(&self) -> Option<&CInputs> {
        match native_host()? {
            "windows-x64" => self.windows_x64.as_ref(),
            "linux-x64" => self.linux_x64.as_ref(),
            _ => None,
        }
    }

    fn host_sources(&self) -> impl Iterator<Item = &PathBuf> {
        self.base
            .sources
            .iter()
            .chain(self.host().into_iter().flat_map(|host| &host.sources))
    }

    fn options(&self, root: &Path) -> COptions {
        let mut include_dirs = Vec::new();
        let mut defines = self.base.defines.clone();
        for layer in std::iter::once(&self.base).chain(self.host()) {
            for dir in &layer.include_dirs {
                let dir = root.join(dir);
                if !include_dirs.contains(&dir) {
                    include_dirs.push(dir);
                }
            }
        }
        if let Some(host) = self.host() {
            defines.extend(host.defines.clone());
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
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("macos", "aarch64") => Some("macos-arm64"),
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
    Wasm32Freestanding,
    Wasm64Freestanding,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Wasm32Wasip3 => "wasm32-wasip3",
            Self::Wasm32Freestanding => "wasm32-freestanding",
            Self::Wasm64Freestanding => "wasm64-freestanding",
        }
    }

    pub fn is_wasm(self) -> bool {
        matches!(
            self,
            Self::Wasm32Wasip3 | Self::Wasm32Freestanding | Self::Wasm64Freestanding
        )
    }

    pub fn is_freestanding_wasm(self) -> bool {
        matches!(self, Self::Wasm32Freestanding | Self::Wasm64Freestanding)
    }

    pub fn requires_package_c_backend(self) -> bool {
        matches!(self, Self::Wasm32Wasip3)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "host" => Ok(Self::Host),
            "wasm32-wasip3" => Ok(Self::Wasm32Wasip3),
            "wasm32-freestanding" => Ok(Self::Wasm32Freestanding),
            "wasm64-freestanding" => Ok(Self::Wasm64Freestanding),
            _ => Err(format!(
                "unsupported platform '{text}'; expected host, wasm32-wasip3, wasm32-freestanding, or wasm64-freestanding"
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
        self.c.as_ref().map(|c| c.options(root))
    }

    pub(crate) fn host_c_sources(&self) -> impl Iterator<Item = &PathBuf> {
        self.c.iter().flat_map(C::host_sources)
    }

    pub(crate) fn declares_host_c_sources(&self) -> bool {
        self.c.as_ref().is_some_and(|c| {
            [Some(&c.base), c.windows_x64.as_ref(), c.linux_x64.as_ref()]
                .into_iter()
                .flatten()
                .any(|inputs| !inputs.sources.is_empty())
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
            self.host_c_sources()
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
}

pub(crate) fn command_world_version(world: &str) -> Option<&str> {
    match world {
        "wasi:cli/command@0.3.0" => Some("0.3.0"),
        "wasi:cli/command@0.3.1" => Some("0.3.1"),
        _ => None,
    }
}

pub(crate) fn manifest_parser_id() -> String {
    let mut bytes =
        Vec::with_capacity(include_bytes!("mod.rs").len() + include_bytes!("validate.rs").len());
    bytes.extend_from_slice(include_bytes!("mod.rs"));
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
            ArtifactKind::Executable if cfg!(windows) => format!("{safe_name}.exe"),
            ArtifactKind::Executable => safe_name,
            ArtifactKind::StaticLibrary if cfg!(windows) => format!("{safe_name}.lib"),
            ArtifactKind::StaticLibrary => format!("lib{safe_name}.a"),
            ArtifactKind::SharedLibrary if cfg!(windows) => format!("{safe_name}.dll"),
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
