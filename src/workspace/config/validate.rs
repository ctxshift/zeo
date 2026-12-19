use super::{
    ArtifactKind, Manifest, Platform, WitBindings, command_world_version, module_path,
    version_numbers, without_current_dir,
};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

impl Manifest {
    pub(super) fn validate(&self, root: Option<&Path>) -> Result<(), String> {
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
        if let Some(root) = root {
            self.validate_source_files(root)?;
        }
        if let Some(c) = &self.c {
            if !matches!(c.language_standard.as_str(), "c99" | "c11" | "c17") {
                return Err("c.language-standard must be c99, c11, or c17".into());
            }
            let inherited = self.common_sources.iter().chain(&self.native_sources);
            validate_source_duplicates(
                "c.sources",
                &c.base.sources,
                inherited.clone(),
                cfg!(windows),
            )?;
            for (host, inputs) in c.host_overrides() {
                validate_source_duplicates(
                    &format!("c.{host}.sources"),
                    &inputs.sources,
                    inherited.clone().chain(&c.base.sources),
                    host.starts_with("windows-") || cfg!(windows),
                )?;
            }
            self.validate_c_inputs("c", &c.base)?;
            for (host, inputs) in c.host_overrides() {
                self.validate_c_inputs(&format!("c.{host}"), inputs)?;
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
            validate_source_duplicates(
                "cpp.sources",
                &cpp.sources,
                std::iter::empty(),
                cfg!(windows),
            )?;
            for source in &cpp.sources {
                relative_path(source).map_err(|_| "cpp.sources must be relative package paths")?;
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
        let common_keys: BTreeSet<_> = self
            .common_sources
            .iter()
            .map(|path| source_key(path, cfg!(windows)))
            .collect();
        for (label, sources) in [
            ("native-sources", &self.native_sources),
            ("wasi-sources", &self.wasi_sources),
        ] {
            if let Some(source) = sources
                .iter()
                .find(|source| common_keys.contains(&source_key(source, cfg!(windows))))
            {
                return Err(format!(
                    "duplicate source '{}' appears in both common-sources and {label}",
                    source.display()
                ));
            }
        }
        for (label, sources) in [
            ("common-sources", &self.common_sources),
            ("native-sources", &self.native_sources),
            ("wasi-sources", &self.wasi_sources),
        ] {
            validate_source_duplicates(label, sources, std::iter::empty(), cfg!(windows))?;
            for source in sources {
                relative_path(source)
                    .map_err(|_| format!("{label} must be relative package paths"))?;
                let extension = source.extension().and_then(|value| value.to_str());
                if label == "wasi-sources" {
                    if !matches!(extension, Some("c" | "cpp" | "cc" | "cxx")) {
                        return Err("wasi-sources must use .c, .cpp, .cc, or .cxx filenames".into());
                    }
                } else if extension != Some("c") {
                    return Err(format!("{label} must use .c filenames"));
                }
                if !source.starts_with(&self.package.source_root) {
                    return Err(format!("{label} must be within source-root"));
                }
            }
        }
        for (host, assets) in &self.native_assets {
            let extensions = match host.as_str() {
                "windows-x64" | "windows-arm64" => ["obj", "lib"],
                "linux-x64" | "linux-arm64" | "macos-arm64" => ["o", "a"],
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
            if let Some(aliases) = &target.native_dependencies {
                if !target.effective_platform().is_freestanding_wasm() {
                    return Err(format!(
                        "target '{name}' can select native-dependencies only for freestanding Wasm"
                    ));
                }
                let mut seen = std::collections::BTreeSet::new();
                for alias in aliases {
                    if !self.dependencies.contains_key(alias) {
                        return Err(format!(
                            "target '{name}' native-dependencies names unknown dependency '{alias}'"
                        ));
                    }
                    if !seen.insert(alias) {
                        return Err(format!(
                            "target '{name}' has duplicate native-dependencies entry '{alias}'"
                        ));
                    }
                }
            }
            match (
                target.kind,
                target.effective_platform(),
                target.world.as_deref(),
            ) {
                (ArtifactKind::Component, Platform::Wasm32Wasip3, Some(world)) => {
                    validate_component_world(world)
                        .map_err(|error| format!("component target '{name}': {error}"))?;
                }
                (ArtifactKind::Component, Platform::Wasm32Wasip3, None) => {
                    return Err(format!("component target '{name}' requires a WIT world"));
                }
                (ArtifactKind::Component, _, _) => {
                    return Err(format!(
                        "component target '{name}' requires platform = 'wasm32-wasip3'"
                    ));
                }
                (_, Platform::Wasm32Wasip3, _) => {
                    return Err(format!(
                        "target '{name}' must use kind = 'component' for wasm32-wasip3"
                    ));
                }
                (_, Platform::Wasm32Freestanding | Platform::Wasm64Freestanding, Some(_)) => {
                    return Err(format!(
                        "freestanding wasm target '{name}' cannot select a WIT world"
                    ));
                }
                (
                    ArtifactKind::StaticLibrary,
                    Platform::Wasm32Freestanding | Platform::Wasm64Freestanding,
                    None,
                ) => {
                    return Err(format!(
                        "freestanding wasm target '{name}' must use kind = 'executable' or 'shared-library'"
                    ));
                }
                (_, Platform::Host, Some(_)) => {
                    return Err(format!("host target '{name}' cannot select a WIT world"));
                }
                (
                    _,
                    Platform::Wasm32Freestanding | Platform::Wasm64Freestanding | Platform::Host,
                    None,
                ) => {}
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
        self.validate_law_targets(root)?;
        crate::build_steps::validate(self)?;
        for name in self.profiles.keys() {
            self.profile(name)?;
        }
        Ok(())
    }

    fn validate_law_targets(&self, root: Option<&Path>) -> Result<(), String> {
        if self.law_targets.is_empty() {
            return Ok(());
        }
        let source_root = root.map(|root| root.join(&self.package.source_root));
        let canonical_root = source_root
            .as_ref()
            .and_then(|root| root.canonicalize().ok());
        let module_directory = |module: &str| {
            source_root
                .as_ref()?
                .join(module.replace('.', "/"))
                .canonicalize()
                .ok()
        };
        let mut roots: Vec<_> = self
            .targets
            .iter()
            .map(|(name, target)| {
                let module = target.root_module.as_str();
                (name, module, module_directory(module))
            })
            .collect();
        for (name, target) in &self.law_targets {
            if self.targets.contains_key(name) {
                return Err(format!(
                    "law target '{name}' shares a name with a build target"
                ));
            }
            let module = target.root_module.as_str();
            let path = module_path(module)?;
            if path.as_os_str().is_empty() {
                return Err(format!(
                    "law target '{name}' requires a distinct, nonempty root-module"
                ));
            }
            let directory = module_directory(module);
            if let (Some(directory), Some(root)) = (&directory, &canonical_root)
                && (directory == root || !directory.starts_with(root) || !directory.is_dir())
            {
                return Err(format!(
                    "law target '{name}' must resolve to a directory beneath source-root"
                ));
            }
            let spelling = source_key(&path, cfg!(windows));
            for (other, other_module, other_directory) in &roots {
                let other_spelling = source_key(&module_path(other_module)?, cfg!(windows));
                if spelling.starts_with(&other_spelling)
                    || other_spelling.starts_with(&spelling)
                    || other_directory
                        .as_ref()
                        .zip(directory.as_ref())
                        .is_some_and(|(left, right)| {
                            left.starts_with(right) || right.starts_with(left)
                        })
                {
                    return Err(format!(
                        "law target '{name}' root-module '{module}' overlaps target '{other}' root-module '{other_module}'"
                    ));
                }
            }
            roots.push((name, module, directory));
        }
        Ok(())
    }

    fn validate_source_files(&self, root: &Path) -> Result<(), String> {
        let source_root = without_current_dir(&self.package.source_root);
        let cpp_sources = self.cpp.iter().flat_map(|cpp| &cpp.sources);
        validate_source_identities(
            root,
            &source_root,
            self.target_c_sources(Platform::Host).chain(cpp_sources),
        )?;
        validate_source_identities(
            root,
            &source_root,
            self.target_c_sources(Platform::Wasm32Wasip3),
        )
    }

    fn validate_c_inputs(&self, label: &str, inputs: &super::CInputs) -> Result<(), String> {
        for directory in &inputs.include_dirs {
            relative_path(directory)
                .map_err(|_| format!("{label}.include-dirs must be relative package paths"))?;
        }
        for (name, value) in &inputs.defines {
            if !name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
                || !name
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
                || value.contains(['\n', '\r', '\0'])
            {
                return Err(format!(
                    "{label}.defines requires C identifiers and single-line values"
                ));
            }
        }
        let source_root = without_current_dir(&self.package.source_root);
        for raw_path in &inputs.sources {
            relative_path(raw_path)
                .map_err(|_| format!("{label}.sources must be relative package paths"))?;
            let source = without_current_dir(raw_path);
            if !source.starts_with(&source_root) || source.extension().is_none_or(|ext| ext != "c")
            {
                return Err(format!(
                    "{label}.sources must be .c files under source-root"
                ));
            }
        }
        Ok(())
    }
}

fn validate_source_duplicates<'a>(
    label: &str,
    sources: &[PathBuf],
    inherited: impl Iterator<Item = &'a PathBuf>,
    ignore_case: bool,
) -> Result<(), String> {
    let mut seen: BTreeSet<_> = inherited
        .map(|path| source_key(path, ignore_case))
        .collect();
    for source in sources {
        if !seen.insert(source_key(source, ignore_case)) {
            return Err(format!(
                "duplicate source '{}' in {label}",
                source.display()
            ));
        }
    }
    Ok(())
}

fn source_key(path: &Path, ignore_case: bool) -> PathBuf {
    let path = path.to_string_lossy().replace('\\', "/");
    let path = if ignore_case {
        path.to_ascii_lowercase()
    } else {
        path
    };
    without_current_dir(Path::new(&path))
}

fn validate_source_identities<'a>(
    root: &Path,
    source_root: &Path,
    sources: impl Iterator<Item = &'a PathBuf>,
) -> Result<(), String> {
    let mut paths = HashSet::new();
    let mut files = HashSet::new();
    for source in sources {
        if relative_path(source).is_err() || !without_current_dir(source).starts_with(source_root) {
            continue;
        }
        // Unmaterialized sources can be supplied by a build step.
        let Ok(path) = root.join(source).canonicalize() else {
            continue;
        };
        if !paths.insert(path.clone())
            || (path.is_file()
                && same_file::Handle::from_path(&path).is_ok_and(|file| !files.insert(file)))
        {
            return Err(format!("duplicate source '{}'", source.display()));
        }
    }
    Ok(())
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
