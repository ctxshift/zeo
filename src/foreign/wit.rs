//! Resolve a component's WIT world from exact project/package sources and the
//! pinned upstream WASI 0.3 WIT releases. No network access occurs here.

use crate::{fingerprint, packages};
use flate2::read::GzDecoder;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use wit_parser::{Resolve, SourceMap, UnresolvedPackageGroup, WorldId};

const WASI_WIT_ARCHIVES: &[(&str, &[u8], &str)] = &[
    (
        "0.3.0",
        include_bytes!("../../assets/wasi-wit-0.3.0.tar.gz"),
        "596182ecd79311c8d010389b78b0253d54bee596254002df504ea5cf0124b894",
    ),
    (
        "0.3.1",
        include_bytes!("../../assets/wasi-wit-0.3.1.tar.gz"),
        "319d0eacc2d7abb8d5ccc44ac0e5c0d1ea0ebd8098ec83569aced46dbf9eb3e8",
    ),
];

struct Group {
    source: String,
    source_files: Vec<(String, String)>,
    identity_files: Vec<(String, String)>,
    parsed: UnresolvedPackageGroup,
}

pub(crate) struct Resolved {
    pub(crate) identity: String,
    pub(crate) resolve: Resolve,
    pub(crate) world_id: WorldId,
    /// The exact selected package closure, with the main package first.
    pub(crate) packages: Vec<(String, Vec<(String, String)>)>,
    pub(crate) source_files: Vec<(String, String)>,
}

fn builtin_sources() -> Result<Vec<Vec<(String, String)>>, String> {
    let mut packages: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for &(version, bytes, checksum) in WASI_WIT_ARCHIVES {
        if fingerprint::bytes(bytes) != checksum {
            return Err(format!(
                "bundled WASI {version} WIT archive failed its pinned SHA-256 check"
            ));
        }
        let mut archive = tar::Archive::new(GzDecoder::new(bytes));
        let prefix = format!("wasi-wit-{version}");
        for entry in archive.entries().map_err(|error| error.to_string())? {
            let mut entry = entry.map_err(|error| error.to_string())?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry.path().map_err(|error| error.to_string())?;
            let parts: Vec<_> = path.components().collect();
            if parts.len() != 3 || parts[0].as_os_str() != prefix.as_str() {
                continue;
            }
            let package = parts[1].as_os_str().to_string_lossy().into_owned();
            let file = parts[2].as_os_str().to_string_lossy().into_owned();
            if std::path::Path::new(&file)
                .extension()
                .is_none_or(|ext| ext != "wit")
            {
                continue;
            }
            if entry.size() > 1_000_000 {
                return Err(format!("bundled WIT file {file} is unexpectedly large"));
            }
            let mut contents = String::new();
            entry
                .read_to_string(&mut contents)
                .map_err(|error| error.to_string())?;
            packages
                .entry(format!("{package}@{version}"))
                .or_default()
                .push((format!("{prefix}/{package}/{file}"), contents));
        }
    }
    Ok(packages.into_values().collect())
}

fn files(directory: &Path) -> Result<Vec<(String, String)>, String> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let kind = std::fs::symlink_metadata(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?
        .file_type();
    if kind.is_symlink() || !kind.is_dir() {
        return Err(format!(
            "WIT directory {} must be a real directory",
            directory.display()
        ));
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().is_some_and(|extension| extension == "wit") {
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
            if !metadata.is_file() || metadata.len() > 1_000_000 {
                return Err(format!(
                    "WIT input {} must be a regular file",
                    path.display()
                ));
            }
            paths.push(path);
        }
    }
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let contents = std::fs::read_to_string(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok((path.display().to_string(), contents))
        })
        .collect()
}

fn local_sources(directory: &Path) -> Result<Vec<Vec<(String, String)>>, String> {
    let mut groups = Vec::new();
    let main = files(directory)?;
    if !main.is_empty() {
        groups.push(main);
    }
    let deps = directory.join("deps");
    if deps.exists()
        && std::fs::symlink_metadata(&deps)
            .map_err(|error| error.to_string())?
            .file_type()
            .is_symlink()
    {
        return Err(format!(
            "WIT dependency directory {} must not be a link",
            deps.display()
        ));
    }
    if deps.is_dir() {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&deps)
            .map_err(|error| error.to_string())?
            .map(|entry| {
                entry
                    .map(|entry| entry.path())
                    .map_err(|error| error.to_string())
            })
            .collect::<Result<_, _>>()?;
        paths.sort();
        for path in paths {
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "WIT dependency {} must not be a link",
                    path.display()
                ));
            }
            let group = if path.is_dir() {
                files(&path)?
            } else if path.extension().is_some_and(|extension| extension == "wit") {
                if !metadata.is_file() || metadata.len() > 1_000_000 {
                    return Err(format!(
                        "WIT dependency {} must be a regular file",
                        path.display()
                    ));
                }
                vec![(
                    path.display().to_string(),
                    std::fs::read_to_string(&path).map_err(|error| error.to_string())?,
                )]
            } else {
                continue;
            };
            if !group.is_empty() {
                groups.push(group);
            }
        }
    }
    Ok(groups)
}

fn add_group(
    groups: &mut BTreeMap<String, Group>,
    source: String,
    files: Vec<(String, String)>,
) -> Result<(), String> {
    let mut map = SourceMap::default();
    for (path, contents) in &files {
        map.push_str(path, contents);
    }
    let parsed = map
        .parse()
        .map_err(|(map, error)| format!("{source}: {}", error.render(&map)))?;
    let name = parsed.main.name.to_string();
    if let Some(previous) = groups.get(&name) {
        return Err(format!(
            "WIT package {name} is provided by both {} and {source}; select one exact version/source",
            previous.source
        ));
    }
    let identity_files = files
        .iter()
        .map(|(path, contents)| {
            let name = Path::new(path)
                .strip_prefix(&source)
                .unwrap_or(Path::new(path))
                .to_string_lossy()
                .replace('\\', "/");
            (name, contents.clone())
        })
        .collect();
    groups.insert(
        name,
        Group {
            source,
            source_files: files,
            identity_files,
            parsed,
        },
    );
    Ok(())
}

fn closure(
    name: &str,
    groups: &BTreeMap<String, Group>,
    visited: &mut BTreeSet<String>,
) -> Result<(), String> {
    if !visited.insert(name.to_owned()) {
        return Ok(());
    }
    let group = groups.get(name).ok_or_else(|| {
        format!(
            "WIT package {name} is missing; add it under wit/ or as a locked package dependency"
        )
    })?;
    for dependency in group.parsed.main.foreign_deps.keys() {
        closure(&dependency.to_string(), groups, visited)?;
    }
    Ok(())
}

pub(crate) fn resolve(graph: &packages::Graph, world: &str) -> Result<String, String> {
    Ok(resolve_full(graph, world)?.identity)
}

pub(crate) fn resolve_full(graph: &packages::Graph, world: &str) -> Result<Resolved, String> {
    let (path, version) = world
        .rsplit_once('@')
        .ok_or("WIT world must pin an exact version")?;
    let (package_path, _) = path
        .split_once('/')
        .ok_or("WIT world must name namespace:package/world@version")?;
    let selected_package = format!("{package_path}@{version}");
    let mut resolve = Resolve::default();
    let mut groups = BTreeMap::new();
    for sources in builtin_sources()? {
        add_group(&mut groups, "pinned WASI release".into(), sources)?;
    }
    for package in graph.packages.values() {
        let wit = package.directory.join("wit");
        for sources in local_sources(&wit)? {
            add_group(&mut groups, wit.display().to_string(), sources)?;
        }
    }
    let mut required = BTreeSet::new();
    closure(&selected_package, &groups, &mut required)?;
    let identity = fingerprint::bytes(
        &serde_json::to_vec(
            &required
                .iter()
                .map(|name| (name, &groups[name].identity_files))
                .collect::<Vec<_>>(),
        )
        .map_err(|error| error.to_string())?,
    );
    let packages = std::iter::once(&selected_package)
        .chain(required.iter().filter(|name| *name != &selected_package))
        .map(|name| (name.clone(), groups[name].identity_files.clone()))
        .collect();
    let source_files = groups[&selected_package].source_files.clone();
    let main = groups.remove(&selected_package).unwrap().parsed;
    let deps = required
        .iter()
        .filter(|name| *name != &selected_package)
        .map(|name| groups.remove(name).unwrap().parsed)
        .collect();
    let main_id = resolve
        .push_groups(main, deps)
        .map_err(|error| format!("cannot resolve {world}: {error:#}"))?;
    let world_id = resolve
        .select_world(&[main_id], Some(world))
        .map_err(|error| format!("cannot select WIT world {world}: {error:#}"))?;
    Ok(Resolved {
        identity,
        resolve,
        world_id,
        packages,
        source_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_world_tracks_locked_dependency_wit_and_ignores_unrelated_worlds() {
        let directory = std::env::temp_dir().join(format!(
            "zeo-wit-resolve-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _cleanup = crate::Scratch(directory.clone());
        let root = directory.join("app");
        let api = directory.join("api");
        std::fs::create_dir_all(root.join("src/app")).unwrap();
        std::fs::create_dir_all(api.join("src")).unwrap();
        std::fs::create_dir_all(api.join("wit")).unwrap();
        std::fs::write(
            root.join("src/app/main.zeo"),
            "fn main() -> i32 { return 0; }",
        )
        .unwrap();
        std::fs::write(
            api.join("src/lib.zeo"),
            "pub fn answer() -> i32 { return 42; }",
        )
        .unwrap();
        std::fs::write(
            root.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'component'\nroot-module = 'app'\nworld = 'demo:api/hello@0.1.0'\n[dependencies]\napi = { path = '../api' }\n",
        ).unwrap();
        std::fs::write(
            api.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'api'\nversion = '0.1.0'\nsource-root = 'src'\n",
        ).unwrap();
        let wit = api.join("wit/api.wit");
        std::fs::write(
            &wit,
            "package demo:api@0.1.0; world hello { export answer: func() -> s32; }",
        )
        .unwrap();
        let manifest = root.join("package.toml");
        let cache = directory.join("cache");
        let graph = packages::Graph::load(&manifest, &cache, true, false).unwrap();
        let wasi_030 = resolve_full(&graph, "wasi:cli/command@0.3.0").unwrap();
        let wasi_031 = resolve_full(&graph, "wasi:cli/command@0.3.1").unwrap();
        assert_ne!(wasi_030.identity, wasi_031.identity);
        let first = resolve(&graph, "demo:api/hello@0.1.0").unwrap();
        assert!(
            resolve(&graph, "demo:api/hello@0.2.0")
                .unwrap_err()
                .contains("missing")
        );
        std::fs::write(
            &wit,
            "package demo:api@0.1.0; world hello { export changed: func() -> s32; }",
        )
        .unwrap();
        let graph = packages::Graph::load(&manifest, &cache, false, true).unwrap();
        let changed = resolve(&graph, "demo:api/hello@0.1.0").unwrap();
        assert_ne!(first, changed);
        std::fs::create_dir_all(root.join("wit/deps")).unwrap();
        std::fs::write(
            &wit,
            "package demo:api@0.1.0; world hello { import demo:types/values@0.1.0; }",
        )
        .unwrap();
        let dependency = root.join("wit/deps/types.wit");
        std::fs::write(
            &dependency,
            "package demo:types@0.1.0; interface values { get: func() -> s32; }",
        )
        .unwrap();
        let graph = packages::Graph::load(&manifest, &cache, false, true).unwrap();
        let with_dependency = resolve(&graph, "demo:api/hello@0.1.0").unwrap();
        std::fs::write(
            &dependency,
            "package demo:types@0.1.0; interface values { changed: func() -> s32; }",
        )
        .unwrap();
        let graph = packages::Graph::load(&manifest, &cache, false, true).unwrap();
        let changed_dependency = resolve(&graph, "demo:api/hello@0.1.0").unwrap();
        assert_ne!(with_dependency, changed_dependency);
        std::fs::write(
            root.join("wit/deps/other.wit"),
            "package demo:other@0.1.0; world unused {}",
        )
        .unwrap();
        let graph = packages::Graph::load(&manifest, &cache, false, true).unwrap();
        assert_eq!(
            resolve(&graph, "demo:api/hello@0.1.0").unwrap(),
            changed_dependency
        );
    }
}
