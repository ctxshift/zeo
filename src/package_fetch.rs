use crate::{config::Manifest, packages};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 10_000;

pub fn run(manifest: &Path, cache: &Path, registry_url: Option<&str>) -> Result<(), String> {
    let lock_exists = manifest
        .canonicalize()
        .map_err(|e| e.to_string())?
        .parent()
        .unwrap()
        .join("package.lock")
        .exists();
    let mut seen = BTreeSet::new();
    fetch_dependencies(manifest, cache, registry_url, &mut seen)?;
    packages::Graph::load(manifest, cache, !lock_exists, lock_exists)?;
    Ok(())
}

fn fetch_dependencies(
    manifest_path: &Path,
    cache: &Path,
    registry_url: Option<&str>,
    seen: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    let manifest_path = manifest_path.canonicalize().map_err(|e| e.to_string())?;
    if !seen.insert(manifest_path.clone()) {
        return Ok(());
    }
    let manifest = Manifest::load(&manifest_path)?;
    let directory = manifest_path.parent().unwrap();
    for dependency in manifest.dependencies.values() {
        let child = if let Some(path) = &dependency.path {
            directory.join(path).join("package.toml")
        } else {
            let registry = dependency.registry.as_deref().unwrap();
            let name = dependency.package.as_deref().unwrap();
            let version = dependency.version.as_deref().unwrap();
            let destination = cache.join(registry).join(name).join(version);
            if !destination.exists() {
                let url = archive_url(registry, name, version, registry_url)?;
                let archive = download(&url)?;
                install(&archive, &destination, name, version)?;
            }
            destination.join("package.toml")
        };
        fetch_dependencies(&child, cache, registry_url, seen)?;
    }
    Ok(())
}

fn archive_url(
    registry: &str,
    name: &str,
    version: &str,
    override_url: Option<&str>,
) -> Result<String, String> {
    if let Some(base) = override_url {
        let base = url::Url::parse(base).map_err(|e| format!("invalid registry URL: {e}"))?;
        if !matches!(base.scheme(), "https" | "http") {
            return Err("registry URL must use HTTP or HTTPS".into());
        }
        return Ok(format!(
            "{}/{registry}/{name}/{version}.tar.gz",
            base.as_str().trim_end_matches('/')
        ));
    }
    if registry != "zeo" {
        return Err(format!(
            "registry '{registry}' needs --registry-url for source archive fetch"
        ));
    }
    Ok(format!(
        "https://github.com/code0100fun/zeo-stdlib/releases/download/{name}-v{version}/{name}-{version}.tar.gz"
    ))
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let response = ureq::get(url)
        .call()
        .map_err(|e| format!("fetch {url}: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .as_reader()
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("fetch {url}: {e}"))?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(format!("fetch {url}: archive exceeds 64 MiB"));
    }
    Ok(bytes)
}

fn install(archive: &[u8], destination: &Path, name: &str, version: &str) -> Result<(), String> {
    let parent = destination.parent().unwrap();
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let staging = parent.join(format!(
        ".fetch-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir(&staging).map_err(|e| e.to_string())?;
    let cleanup = crate::Scratch(staging.clone());
    let gzip = flate2::read::GzDecoder::new(archive);
    let mut tar = tar::Archive::new(gzip);
    let mut total = 0u64;
    let mut names = BTreeSet::new();
    for (index, entry) in tar.entries().map_err(|e| e.to_string())?.enumerate() {
        if index >= MAX_ENTRIES {
            return Err("package archive has too many entries".into());
        }
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
            || !names.insert(path.clone())
        {
            return Err(format!(
                "unsafe or repeated package archive path: {}",
                path.display()
            ));
        }
        let target = staging.join(&path);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        } else if entry.header().entry_type().is_file() {
            total = total
                .checked_add(entry.size())
                .ok_or("package archive exceeds unpacked size limit")?;
            if total > MAX_UNPACKED_BYTES {
                return Err("package archive exceeds unpacked size limit".into());
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut file).map_err(|e| e.to_string())?;
            file.flush().map_err(|e| e.to_string())?;
        } else {
            return Err(format!(
                "unsupported package archive entry: {}",
                path.display()
            ));
        }
    }
    let manifest = Manifest::load(&staging.join("package.toml"))?;
    if manifest.package.name != name || manifest.package.version != version {
        return Err("package archive name/version differs from requested dependency".into());
    }
    for path in &names {
        if path != Path::new("package.toml")
            && !path.starts_with(&manifest.package.source_root)
            && !manifest.package.source_root.starts_with(path)
        {
            return Err(format!(
                "package archive contains a file outside source-root: {}",
                path.display()
            ));
        }
    }
    let source = staging.join(&manifest.package.source_root);
    if !source.is_dir() {
        return Err("package archive has no source-root directory".into());
    }
    std::fs::rename(&staging, destination).map_err(|e| e.to_string())?;
    drop(cleanup);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn archive(name: &str, version: &str, dependencies: &str) -> Vec<u8> {
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(gzip);
        let manifest = format!(
            "manifest-version = 1\n[package]\nname = '{name}'\nversion = '{version}'\nsource-root = 'src'\n{dependencies}"
        );
        for (path, bytes) in [
            ("package.toml", manifest.as_bytes()),
            ("src/lib.zeo", b"pub fn answer() -> i32 { 42 }".as_slice()),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, bytes).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn fetches_transitive_packages_and_verifies_locked_bytes() {
        let directory = std::env::temp_dir().join(format!(
            "zeo-fetch-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let cleanup = crate::Scratch(directory.clone());
        let root = directory.join("package.toml");
        std::fs::write(
            &root,
            "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\ncore = { registry = 'zeo', package = 'core', version = '0.1.0' }\n",
        )
        .unwrap();
        std::fs::create_dir(directory.join("src")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 1024];
                let size = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..size]);
                let body = if request.contains("/zeo/core/0.1.0.tar.gz") {
                    archive(
                        "core",
                        "0.1.0",
                        "[dependencies]\ndata = { registry = 'zeo', package = 'data', version = '0.1.0' }\n",
                    )
                } else {
                    assert!(request.contains("/zeo/data/0.1.0.tar.gz"));
                    archive("data", "0.1.0", "")
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let cache = directory.join("cache");
        run(&root, &cache, Some(&format!("http://127.0.0.1:{port}"))).unwrap();
        server.join().unwrap();
        assert!(directory.join("package.lock").exists());
        assert!(cache.join("zeo/data/0.1.0/src/lib.zeo").exists());
        assert!(packages::Graph::load(&root, &cache, false, true).is_ok());
        std::fs::write(cache.join("zeo/data/0.1.0/src/lib.zeo"), "changed").unwrap();
        assert!(packages::Graph::load(&root, &cache, false, true).is_err());
        assert!(run(&root, &cache, None).is_err());
        drop(cleanup);
    }

    #[test]
    fn rejects_bad_archive_without_installing_it() {
        let directory = std::env::temp_dir().join(format!(
            "zeo-fetch-reject-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let destination = directory.join("zeo/core/0.1.0");
        let cleanup = crate::Scratch(directory);
        let archive = archive("wrong", "0.1.0", "");
        assert!(install(&archive, &destination, "core", "0.1.0").is_err());
        assert!(!destination.exists());
        drop(cleanup);
    }
}
