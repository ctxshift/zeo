use crate::{config::Manifest, fingerprint, identity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub struct Package {
    pub manifest: Manifest,
    pub directory: PathBuf,
    pub dependencies: BTreeMap<String, String>,
    pub payload: Option<BTreeMap<String, String>>,
    pub generated: BTreeMap<String, PathBuf>,
    pub wit_generated: Option<PathBuf>,
}

pub struct Graph {
    pub root: String,
    pub packages: BTreeMap<String, Package>,
    pub(crate) lock_sha256: Option<String>,
}

pub struct NativeSource {
    pub path: PathBuf,
    pub(crate) editable_root: Option<PathBuf>,
    pub(crate) package_id: String,
    pub file_hash: String,
    pub input_hash: String,
    pub path_set_hash: String,
    pub(crate) c_options: Option<crate::config::COptions>,
}

pub struct CppSource {
    pub path: PathBuf,
    pub include_dirs: Vec<PathBuf>,
    pub standard: String,
    pub defines: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub(super) struct Lock {
    lock_version: u32,
    root: String,
    packages: Vec<LockedPackage>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct LockedPackage {
    id: String,
    name: String,
    version: String,
    source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_hash: Option<String>,
    dependencies: BTreeMap<String, String>,
}

impl Lock {
    pub(super) fn read(path: &Path) -> Result<Option<Self>, String> {
        Ok(Self::read_with_digest(path)?.map(|(lock, _)| lock))
    }

    fn read_with_digest(path: &Path) -> Result<Option<(Self, String)>, String> {
        let text = match std::fs::read_to_string(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            result => result.map_err(|error| format!("{}: {error}", path.display()))?,
        };
        let lock: Self =
            toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        if lock.lock_version != 1 {
            return Err(format!("{}: unsupported lock-version", path.display()));
        }
        Ok(Some((lock, fingerprint::bytes(text.as_bytes()))))
    }

    pub(super) fn registry_hash(
        &self,
        registry: &str,
        name: &str,
        version: &str,
    ) -> Result<Option<&str>, String> {
        let id = identity::published_package(name, registry, version);
        self.packages
            .iter()
            .find(|package| package.id == id)
            .map(|package| {
                package
                    .content_hash
                    .as_deref()
                    .ok_or_else(|| format!("missing locked content hash for {name} {version}"))
            })
            .transpose()
    }
}

pub(super) fn validate_published(
    manifest: &Manifest,
    name: &str,
    version: &str,
) -> Result<(), String> {
    if manifest.package.name != name || manifest.package.version != version {
        return Err("published package name/version does not match the requested source".into());
    }
    if manifest
        .dependencies
        .values()
        .any(|dependency| dependency.path.is_some())
    {
        return Err(format!(
            "published package '{name}' cannot depend on editable paths"
        ));
    }
    Ok(())
}

pub(super) fn verify_payload(
    directory: &Path,
    manifest: &Manifest,
    expected: &str,
) -> Result<(), String> {
    if payload_hash(directory, manifest)? != expected {
        return Err(format!(
            "locked package {} {} failed content integrity verification",
            manifest.package.name, manifest.package.version
        ));
    }
    Ok(())
}

pub(super) fn payload_hash(directory: &Path, manifest: &Manifest) -> Result<String, String> {
    let root = directory
        .canonicalize()
        .map_err(|error| error.to_string())?;
    Ok(identity::package_integrity(&content_payload(
        &root, manifest,
    )?))
}

struct Resolver<'a> {
    workspace: PathBuf,
    cache: &'a Path,
    graph: Graph,
    records: BTreeMap<String, LockedPackage>,
    visiting: BTreeSet<PathBuf>,
    visited: BTreeMap<PathBuf, String>,
}

impl Graph {
    fn link_order(&self) -> Vec<&Package> {
        let mut incoming: BTreeMap<&str, usize> =
            self.packages.keys().map(|id| (id.as_str(), 0)).collect();
        for package in self.packages.values() {
            for dependency in package.dependencies.values() {
                *incoming.get_mut(dependency.as_str()).unwrap() += 1;
            }
        }
        let mut ready: BTreeSet<&str> = incoming
            .iter()
            .filter_map(|(id, count)| (*count == 0).then_some(*id))
            .collect();
        let mut ordered = Vec::new();
        while let Some(id) = ready.pop_first() {
            let package = &self.packages[id];
            ordered.push(package);
            for dependency in package.dependencies.values() {
                let count = incoming.get_mut(dependency.as_str()).unwrap();
                *count -= 1;
                if *count == 0 {
                    ready.insert(dependency);
                }
            }
        }
        ordered
    }

    pub fn native_assets(&self, target: Option<&str>) -> Result<Vec<PathBuf>, String> {
        let mut inputs = Vec::new();
        for package in self.link_order() {
            if package.manifest.native_assets.is_empty() {
                continue;
            }
            let target = target.ok_or(
                "native package assets support Windows and Linux x64 and arm64, and macOS arm64",
            )?;
            let assets = package.manifest.native_assets.get(target).ok_or_else(|| {
                format!(
                    "package '{}' has no native assets for {target}",
                    package.manifest.package.name
                )
            })?;
            let root = package
                .directory
                .join(&package.manifest.package.source_root)
                .canonicalize()
                .map_err(|error| error.to_string())?;
            for input in &assets.link_inputs {
                let path = package
                    .directory
                    .join(input)
                    .canonicalize()
                    .map_err(|error| format!("native asset '{}': {error}", input.display()))?;
                if !path.starts_with(&root) || !path.is_file() {
                    return Err(format!(
                        "native asset '{}' escapes source-root or is not a file",
                        input.display()
                    ));
                }
                if let Some(payload) = &package.payload {
                    let relative = input
                        .to_str()
                        .ok_or("native asset path must be UTF-8")?
                        .replace('\\', "/");
                    let digest = fingerprint::file(&path)?;
                    if payload.get(&relative) != Some(&digest) {
                        return Err(format!(
                            "native asset '{}' differs from the locked package payload",
                            input.display()
                        ));
                    }
                }
                inputs.push(crate::project::lexical_key(&path).map_err(|error| error.to_string())?);
            }
        }
        Ok(inputs)
    }

    pub fn native_sources(
        &self,
        platform: crate::config::Platform,
        target: Option<&str>,
    ) -> Result<Vec<NativeSource>, String> {
        self.collect_native_sources(platform, target, None)
    }

    pub(crate) fn freestanding_native_sources(
        &self,
        target: &crate::config::Target,
        project: &crate::project::Project,
        import_files: impl IntoIterator<Item = usize>,
    ) -> Result<Vec<NativeSource>, String> {
        let platform = target.effective_platform();
        let root = &self.packages[&self.root];
        let mut selected = BTreeSet::from([self.root.as_str()]);
        let mut pending = Vec::new();
        for file in import_files {
            let module = &project.sources[file].module;
            let (owner, _) = module
                .rsplit_once(':')
                .ok_or("foreign import has no owning package")?;
            pending.push(owner);
        }
        let root_uses_native =
            root.manifest.has_c_backend(platform) || pending.contains(&self.root.as_str());
        // Root native code may call directly into any dependency. Its target can
        // narrow those edges explicitly. Zeo foreign imports in a dependency
        // independently require that package and its entire native closure.
        pending.retain(|&id| id != self.root);
        if let Some(aliases) = &target.native_dependencies {
            pending.extend(
                aliases
                    .iter()
                    .map(|alias| root.dependencies[alias].as_str()),
            );
        } else if root_uses_native {
            return self.native_sources(platform, None);
        } else {
            // Ordinary packages can contribute native-only exports. The compiler
            // also resolves std/core namespaces for primitive operations alone.
            // These imports do not require the libraries' native implementations.
            let mut ordinary: Vec<_> = root.dependencies.values().map(String::as_str).collect();
            while let Some(id) = ordinary.pop() {
                let package = &self.packages[id];
                if crate::intrinsics::is_library(&package.manifest.package.name)
                    || !selected.insert(id)
                {
                    continue;
                }
                let dependencies = package.dependencies.values().map(String::as_str);
                if package.manifest.has_c_backend(platform) {
                    pending.extend(dependencies);
                } else {
                    ordinary.extend(dependencies);
                }
            }
        }
        let mut expanded = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if expanded.insert(id) {
                selected.insert(id);
                pending.extend(self.packages[id].dependencies.values().map(String::as_str));
            }
        }
        self.collect_native_sources(platform, None, Some(&selected))
    }

    fn collect_native_sources(
        &self,
        platform: crate::config::Platform,
        target: Option<&str>,
        selected_packages: Option<&BTreeSet<&str>>,
    ) -> Result<Vec<NativeSource>, String> {
        let mut sources = Vec::new();
        for (id, package) in &self.packages {
            if selected_packages.is_some_and(|selected| !selected.contains(id.as_str())) {
                continue;
            }
            let selected = if platform.is_wasm() {
                &package.manifest.wasi_sources
            } else {
                &package.manifest.native_sources
            };
            if platform.is_wasm()
                && selected.is_empty()
                && (!package.manifest.native_sources.is_empty()
                    || package.manifest.declares_host_c_sources()
                    || !package.manifest.native_assets.is_empty()
                    || package
                        .manifest
                        .cpp
                        .as_ref()
                        .is_some_and(|cpp| !cpp.sources.is_empty()))
            {
                return Err(format!(
                    "package '{}' has host native code but no wasi-sources backend for {}",
                    package.manifest.package.name,
                    platform.as_str()
                ));
            }
            let mut legacy = package
                .manifest
                .common_sources
                .iter()
                .chain(selected)
                .peekable();
            let mut external = package
                .manifest
                .native_c_sources(target)
                .filter(|_| !platform.is_wasm())
                .peekable();
            if legacy.peek().is_none() && external.peek().is_none() {
                continue;
            }
            let (full_input_hash, path_set_hash, wasm_input_hash) =
                if let Some(payload) = &package.payload {
                    (
                        Some(identity::package_integrity(payload)),
                        fingerprint::bytes(
                            &serde_json::to_vec(&payload.keys().collect::<Vec<_>>())
                                .map_err(|e| e.to_string())?,
                        ),
                        None,
                    )
                } else {
                    let mode = if platform.is_wasm() {
                        PayloadMode::SkipZeoContent
                    } else {
                        PayloadMode::PathsOnly
                    };
                    let editable_payload =
                        collect_payload_with_mode(&package.directory, &package.manifest, mode)?;
                    // A newly added header can shadow a header in an old dependency file.
                    // Track package paths separately from unrelated .zeo file contents.
                    let path_set_hash = fingerprint::bytes(
                        &serde_json::to_vec(&editable_payload.keys().collect::<Vec<_>>())
                            .map_err(|e| e.to_string())?,
                    );
                    let wasm_input = platform
                        .is_wasm()
                        .then(|| identity::package_integrity(&editable_payload));
                    (None, path_set_hash, wasm_input)
                };
            let source_root = package
                .directory
                .join(&package.manifest.package.source_root)
                .canonicalize()
                .map_err(|error| error.to_string())?;
            let compiler_directory = crate::project::lexical_key(&package.directory)
                .map_err(|error| error.to_string())?;
            let c_options = package.manifest.c_options_for(&compiler_directory, target);
            let native_defaults = crate::config::COptions::native_defaults(target);
            for (source, options) in legacy
                .map(|source| (source, native_defaults.clone()))
                .chain(external.map(|source| (source, c_options.clone())))
            {
                let raw_path = package.directory.join(source);
                let meta = std::fs::symlink_metadata(&raw_path)
                    .map_err(|error| format!("native source '{}': {error}", source.display()))?;
                if meta.file_type().is_symlink() {
                    return Err(format!(
                        "native source '{}' escapes source-root or is not a file",
                        source.display()
                    ));
                }
                let path = raw_path
                    .canonicalize()
                    .map_err(|error| format!("native source '{}': {error}", source.display()))?;
                if !path.starts_with(&source_root) || !path.is_file() {
                    return Err(format!(
                        "native source '{}' escapes source-root or is not a file",
                        source.display()
                    ));
                }
                let relative = crate::config::without_current_dir(source)
                    .to_str()
                    .ok_or("native source path must be UTF-8")?
                    .replace('\\', "/");
                let file_hash = fingerprint::file(&path)?;
                if let Some(payload) = &package.payload
                    && payload.get(&relative) != Some(&file_hash)
                {
                    return Err(format!(
                        "native source '{}' differs from the package payload",
                        source.display()
                    ));
                }
                let input_hash = if let Some(hash) = &full_input_hash {
                    hash.clone()
                } else if let Some(hash) = &wasm_input_hash {
                    hash.clone()
                } else {
                    file_hash.clone()
                };
                sources.push(NativeSource {
                    path: crate::project::lexical_key(&path).map_err(|error| error.to_string())?,
                    editable_root: package
                        .payload
                        .is_none()
                        .then(|| compiler_directory.clone()),
                    package_id: id.clone(),
                    file_hash,
                    input_hash,
                    path_set_hash: path_set_hash.clone(),
                    c_options: options,
                });
            }
        }
        Ok(sources)
    }

    pub fn cpp_sources(&self) -> Result<Vec<CppSource>, String> {
        let mut sources = Vec::new();
        for package in self.packages.values() {
            let Some(cpp) = &package.manifest.cpp else {
                continue;
            };
            if cpp.sources.is_empty() {
                continue;
            }
            let source_root = package
                .directory
                .join(&package.manifest.package.source_root)
                .canonicalize()
                .map_err(|error| error.to_string())?;
            for source in &cpp.sources {
                let raw_path = package.directory.join(source);
                let meta = std::fs::symlink_metadata(&raw_path)
                    .map_err(|error| format!("C++ source '{}': {error}", source.display()))?;
                if meta.file_type().is_symlink() {
                    return Err(format!(
                        "C++ source '{}' escapes source-root or is not a file",
                        source.display()
                    ));
                }
                let path = raw_path
                    .canonicalize()
                    .map_err(|error| format!("C++ source '{}': {error}", source.display()))?;
                if !path.starts_with(&source_root) || !path.is_file() {
                    return Err(format!(
                        "C++ source '{}' escapes source-root or is not a file",
                        source.display()
                    ));
                }
                let relative = source
                    .to_str()
                    .ok_or("C++ source path must be UTF-8")?
                    .replace('\\', "/");
                if let Some(payload) = &package.payload
                    && payload.get(&relative) != Some(&fingerprint::file(&path)?)
                {
                    return Err(format!(
                        "C++ source '{}' differs from package payload",
                        source.display()
                    ));
                }
                sources.push(CppSource {
                    path,
                    include_dirs: cpp
                        .include_dirs
                        .iter()
                        .map(|directory| package.directory.join(directory))
                        .collect(),
                    standard: cpp.language_standard.clone(),
                    defines: cpp.defines.clone(),
                });
            }
        }
        Ok(sources)
    }

    pub fn load(
        manifest: &Path,
        cache: &Path,
        update: bool,
        require_lock: bool,
    ) -> Result<Self, String> {
        let manifest = manifest.canonicalize().map_err(|e| e.to_string())?;
        let workspace = manifest
            .parent()
            .ok_or_else(|| format!("{}: missing workspace directory", manifest.display()))?
            .to_owned();
        let lock_path = workspace.join("package.lock");
        let (saved, lock_sha256) = if !update || require_lock {
            Lock::read_with_digest(&lock_path)?
                .map_or((None, None), |(lock, digest)| (Some(lock), Some(digest)))
        } else {
            (None, None)
        };
        let root_manifest = Manifest::load(&manifest)?;
        if !update && saved.is_none() && (require_lock || !root_manifest.dependencies.is_empty()) {
            return Err(format!(
                "{}: missing lockfile; run zeo lock explicitly before building dependencies",
                lock_path.display()
            ));
        }
        let mut resolver = Resolver {
            workspace,
            cache,
            graph: Graph {
                root: String::new(),
                packages: BTreeMap::new(),
                lock_sha256,
            },
            records: BTreeMap::new(),
            visiting: BTreeSet::new(),
            visited: BTreeMap::new(),
        };
        let root = resolver.package(&manifest, None, Some(root_manifest))?;
        resolver.graph.root.clone_from(&root);
        let actual = Lock {
            lock_version: 1,
            root,
            packages: resolver.records.into_values().collect(),
        };
        if update {
            if let Some(saved) = &saved {
                for record in &actual.packages {
                    if record.source.starts_with("registry:")
                        && let Some(previous) = saved.packages.iter().find(|p| p.id == record.id)
                        && previous.content_hash != record.content_hash
                    {
                        return Err(format!(
                            "locked package {} {} from {} failed content integrity verification; restore its locked source",
                            record.name, record.version, record.source
                        ));
                    }
                }
            }
            let text = toml::to_string_pretty(&actual).map_err(|e| e.to_string())?;
            crate::cache::publish(&lock_path, text.as_bytes())?;
        } else if let Some(saved) = saved {
            for record in &actual.packages {
                if let Some(previous) = saved.packages.iter().find(|p| p.id == record.id)
                    && previous.content_hash != record.content_hash
                {
                    return Err(format!(
                        "locked package {} {} from {} failed content integrity verification; restore its locked source",
                        record.name, record.version, record.source
                    ));
                }
            }
            if saved != actual {
                return Err(format!(
                    "{}: dependency resolution differs from the lockfile; run zeo lock explicitly to update it",
                    lock_path.display()
                ));
            }
        }
        Ok(resolver.graph)
    }
}

impl Resolver<'_> {
    fn package(
        &mut self,
        manifest_path: &Path,
        published: Option<(&str, &str, &str)>,
        loaded: Option<Manifest>,
    ) -> Result<String, String> {
        let directory = manifest_path
            .parent()
            .ok_or_else(|| format!("{}: missing package directory", manifest_path.display()))?
            .canonicalize()
            .map_err(|e| format!("{}: missing locked package source ({e}); populate the package cache explicitly", manifest_path.display()))?;
        if !manifest_path.is_file() {
            return Err(format!(
                "{}: missing locked package manifest; populate the package cache explicitly",
                manifest_path.display()
            ));
        }
        if self.visiting.contains(&directory) {
            return Err(format!(
                "{}: cross-package dependency/import cycle",
                manifest_path.display()
            ));
        }
        if let Some(id) = self.visited.get(&directory) {
            // Published instances must not acquire identity from a path alias.
            let record = &self.records[id];
            let expected = published.map(|(registry, _, _)| format!("registry:{registry}"));
            if expected.as_deref().unwrap_or("path") != record.source {
                return Err(
                    "one package directory cannot represent different source identities".into(),
                );
            }
            if published
                .is_some_and(|(_, name, version)| name != record.name || version != record.version)
            {
                return Err("published package alias has inconsistent name/version".into());
            }
            return Ok(id.clone());
        }
        self.visiting.insert(directory.clone());
        let manifest = match loaded {
            Some(manifest) => manifest,
            None => Manifest::load(manifest_path)?,
        };
        let payload = if published.is_some() {
            Some(content_payload(&directory, &manifest)?)
        } else {
            None
        };
        let (source, path, content_hash) = if let Some((registry, name, version)) = published {
            validate_published(&manifest, name, version)?;
            (
                format!("registry:{registry}"),
                None,
                Some(identity::package_integrity(payload.as_ref().unwrap())),
            )
        } else {
            (
                String::from("path"),
                Some(relative(&self.workspace, &directory)?),
                None,
            )
        };
        let id = if let Some((registry, _, version)) = published {
            identity::published_package(&manifest.package.name, registry, version)
        } else {
            identity::editable_package(&manifest.package.name, path.as_deref().unwrap())
        };
        let mut dependencies = BTreeMap::new();
        for (alias, dependency) in &manifest.dependencies {
            let child = if let Some(path) = &dependency.path {
                self.package(&directory.join(path).join("package.toml"), None, None)?
            } else {
                let registry = dependency.registry.as_deref().unwrap();
                let name = dependency.package.as_deref().unwrap();
                let version = dependency.version.as_deref().unwrap();
                let path = self
                    .cache
                    .join(registry)
                    .join(name)
                    .join(version)
                    .join("package.toml");
                self.package(&path, Some((registry, name, version)), None)?
            };
            dependencies.insert(alias.clone(), child);
        }
        self.records.insert(
            id.clone(),
            LockedPackage {
                id: id.clone(),
                name: manifest.package.name.clone(),
                version: manifest.package.version.clone(),
                source,
                path,
                content_hash,
                dependencies: dependencies.clone(),
            },
        );
        self.graph.packages.insert(
            id.clone(),
            Package {
                manifest,
                directory: directory.clone(),
                dependencies,
                payload,
                generated: BTreeMap::new(),
                wit_generated: None,
            },
        );
        self.visiting.remove(&directory);
        self.visited.insert(directory, id.clone());
        Ok(id)
    }
}

fn relative(base: &Path, target: &Path) -> Result<String, String> {
    let base: Vec<_> = base.components().collect();
    let target: Vec<_> = target.components().collect();
    let common = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return Err("editable packages must share the workspace filesystem root".into());
    }
    let mut result = PathBuf::new();
    for _ in common..base.len() {
        result.push("..");
    }
    for part in &target[common..] {
        result.push(part.as_os_str());
    }
    if result.as_os_str().is_empty() {
        result.push(".");
    }
    Ok(result
        .to_str()
        .ok_or("package paths must be UTF-8")?
        .replace('\\', "/"))
}

#[derive(Clone, Copy)]
enum PayloadMode {
    Full,
    SkipZeoContent,
    PathsOnly,
}

// The supported package payload is its manifest, source-root tree, and WIT tree.
// Relative names and byte digests make integrity independent of cache location.
fn content_payload(
    directory: &Path,
    manifest: &Manifest,
) -> Result<BTreeMap<String, String>, String> {
    collect_payload_with_mode(directory, manifest, PayloadMode::Full)
}

fn collect_payload_with_mode(
    directory: &Path,
    manifest: &Manifest,
    mode: PayloadMode,
) -> Result<BTreeMap<String, String>, String> {
    let mut files = BTreeMap::new();
    collect_content(directory, &directory.join("package.toml"), mode, &mut files)?;
    collect_content(
        directory,
        &directory.join(&manifest.package.source_root),
        mode,
        &mut files,
    )?;
    if directory.join("wit").exists() {
        collect_content(directory, &directory.join("wit"), mode, &mut files)?;
    }
    if !matches!(mode, PayloadMode::PathsOnly)
        && files.get("package.toml") != Some(&manifest.fingerprint)
    {
        return Err("package manifest changed during resolution; retry".into());
    }
    Ok(files)
}

fn collect_content(
    root: &Path,
    path: &Path,
    mode: PayloadMode,
    files: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if metadata.file_type().is_symlink()
        || !path
            .canonicalize()
            .map_err(|e| e.to_string())?
            .starts_with(root)
    {
        return Err(format!(
            "{}: published package payload must not contain links or external paths",
            path.display()
        ));
    }
    let name = path
        .strip_prefix(root)
        .unwrap()
        .to_str()
        .ok_or("package paths must be UTF-8")?
        .replace('\\', "/");
    if metadata.is_file() {
        let value = match mode {
            PayloadMode::Full => fingerprint::file(path)?,
            PayloadMode::SkipZeoContent => {
                if path.extension().is_some_and(|ext| ext == "zeo") {
                    String::from("zeo-source")
                } else {
                    fingerprint::file(path)?
                }
            }
            PayloadMode::PathsOnly => String::new(),
        };
        files.insert(name, value);
    } else if metadata.is_dir() {
        files.insert(name, String::from("directory"));
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            collect_content(root, &entry.map_err(|e| e.to_string())?.path(), mode, files)?;
        }
    } else {
        return Err("unsupported package payload file kind".into());
    }
    Ok(())
}
